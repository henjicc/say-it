//! 演示只绑定原生动画节点。引擎收真实识别事件时，演示整棵卸载，避免示例混入草稿。
use super::*;
use nsh_core::{TransformKind, platform::Lifecycle};
const PHRASE: &str = "下午三点开会，记得带周报";
const SEND: &str = "M12 20V4m-7 7 7-7 7 7";

fn should_animate(preview: bool, lifecycle: Lifecycle, window: Option<(bool, bool)>) -> bool {
    preview
        || (lifecycle != Lifecycle::Background
            && window.is_some_and(|(visible, focused)| visible && focused))
}

fn should_animate_visible(
    preview: bool,
    lifecycle: Lifecycle,
    window: Option<(bool, bool)>,
) -> bool {
    preview || (lifecycle != Lifecycle::Background && window.is_some_and(|(visible, _)| visible))
}

fn demo_active(preview: bool) -> Memo<bool> {
    computed(move || {
        should_animate(
            preview,
            lifecycle(),
            desk::window_state().map(|w| (w.visible, w.focused)),
        )
    })
}

fn progress_active(preview: bool) -> Memo<bool> {
    computed(move || {
        should_animate_visible(
            preview,
            lifecycle(),
            desk::window_state().map(|w| (w.visible, w.focused)),
        )
    })
}

fn timeline_with(s: Studio, ms: f32, still: f32, running: Memo<bool>) -> AnimatedValue {
    #[cfg(windows)]
    if s.preview {
        if let Some(frame) = screenshot::frame() {
            return animated_value(frame);
        }
    }
    let clock = animated_value(0.);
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

pub(crate) fn timeline(s: Studio, ms: f32, still: f32) -> AnimatedValue {
    timeline_with(s, ms, still, demo_active(s.preview))
}

fn progress_timeline(s: Studio, ms: f32, still: f32) -> AnimatedValue {
    timeline_with(s, ms, still, progress_active(s.preview))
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
                .bg(rgb(if small { on_accent() } else { t.fg }))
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
    let sound = clock.interpolate(&[0., 54., 57., 100.], &[1., 1., 0., 0.]);
    let visible = clock.interpolate(
        &[0., 15., 16., 17., 19., 63., 64., 65., 67., 100.],
        &[0., 0., 0.77, 0.96, 1., 1., 0.23, 0.04, 0., 0.],
    );
    let processing = envelope(clock, 55., 66.);
    view()
        .relative()
        .items_center()
        .justify_center()
        .w(px(96.))
        .h(px(32.))
        .bind_opacity(&visible)
        .bind_translate_y(&visible.mul(-10.).add(10.))
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .rounded_full()
                .bg(t.surface_bg())
                .border_1()
                .border_color(rgb(t.edge))
                .bind_transform(
                    TransformKind::ScaleX,
                    &clock.interpolate(
                        &[0., 55., 56., 57., 59., 100.],
                        &[1., 1., 0.904, 0.88, 0.875, 0.875],
                    ),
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
                    let phase = clock.add(15. - i as f32 * 1.5).modulo(15.);
                    view()
                        .rounded_full()
                        .w(px(3.))
                        .h(px(3.))
                        .bg(rgb(t.fg))
                        .bind_opacity(&phase.interpolate(&[0., 4.5, 15.], &[0.25, 1., 0.25]))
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
            let visible = clock.interpolate(&[0., time, time + 2.5, 100.], &[0., 0., 1., 1.]);
            view().bind_opacity(&visible).child(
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
                                    .bind_color(&color(t.faint, on_accent())),
                            )
                        }),
                )
                .child(
                    line(label, if compact { 12. } else { 13. }, t.muted)
                        .bind_color(&color(if done { t.muted } else { t.faint }, t.fg)),
                )
        }))
}

fn cursor(clock: AnimatedValue, shake: bool, direct: bool, rapid: Option<u8>) -> View {
    let (dx, dy) = if rapid.is_some() {
        (clock.mul(0.), clock.mul(0.))
    } else if shake {
        let times = if direct {
            [0., 2., 4., 6., 8., 10., 100.]
        } else {
            [0., 3., 6.5, 10., 13.5, 16., 100.]
        };
        let amount = clock.interpolate(&times, &[0., -1., 1., -1., 1., 0., 0.]);
        (amount.mul(44.), amount.mul(6.))
    } else {
        let amount = clock.interpolate(
            &[0., 4., 9., 14., 18., 100.],
            &[1., 0.90, 0.5, 0.10, 0., 0.],
        );
        (amount.mul(-180.), amount.mul(-60.))
    };
    let src = nsh_core::element::ImageSrc::svg_markup(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="22" viewBox="0 0 18 22"><path fill="#{:06x}" stroke="#{:06x}" d="M1 1 L1 17 L5.5 13 L8.5 20 L11 19 L8 12.2 L14 12.2 Z" stroke-width="1.2" stroke-linejoin="round"/></svg>"##,
        theme().fg,
        theme().bg
    ));
    view()
        .absolute()
        .left(px(if direct { 340. } else { 250. }))
        .top(px(if direct { 96. } else { 80. }))
        .bind_translate_x(&dx)
        .bind_translate_y(&dy)
        .when_some(rapid, |v, n| {
            let period = 16. / n as f32;
            let pulse = clock
                .modulo(period)
                .interpolate(&[0., period * 0.4, period], &[0., -0.28, 0.]);
            let active = clock.interpolate(&[0., 16., 16.1, 100.], &[1., 1., 0., 0.]);
            v.bind_scale(&pulse.mul(&active).add(1.))
        })
        .pointer_events(PointerEvents::None)
        .child(svg(src).w(px(18.)).h(px(22.)))
}

fn orb(clock: AnimatedValue, shake: bool) -> View {
    let speaking = clock.interpolate(&[0., 21., 23., 47., 49., 100.], &[0., 0., 1., 1., 0., 0.]);
    let pop = clock.interpolate(
        &[0., 16., 17., 18., 20., 100.],
        &[0., 0., 0.72, 0.94, 1., 1.],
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
        .when(shake, |v| v.bind_scale(&pop).bind_opacity(&pop))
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
        .children(
            [if shake { 22. } else { 20. }, 48.]
                .into_iter()
                .map(|start| {
                    let spread = clock.interpolate(
                        &[0., start, start + 0.5, start + 3., start + 6., 100.],
                        &[0.4, 0.4, 0.4, 1.34, 1.8, 1.8],
                    );
                    let alpha = clock.interpolate(
                        &[0., start, start + 0.5, start + 3., start + 6., 100.],
                        &[0., 0., 1., 0.32, 0., 0.],
                    );
                    view()
                        .absolute()
                        .left(px(2.))
                        .top(px(2.))
                        .w(px(36.))
                        .h(px(36.))
                        .rounded_full()
                        .border(px(2.))
                        .border_color(rgb(accent()))
                        .bind_scale(&spread)
                        .bind_opacity(&alpha)
                }),
        )
}

fn shortcut(s: Studio, clock: AnimatedValue, live: bool) -> View {
    let t = theme();
    let hold = if s.page.get() == Page::Assistant {
        s.prefs
            .with(|p| p.assistant_holds.get(s.tab.get()).copied().unwrap_or(false))
    } else {
        shortcuts::hold(s)
    };
    let pressed = if !live && hold {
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
            .bind_color(&pressed.interpolate_colors(&[0., 1.], &[rgb(t.fg), rgb(on_accent())])),
        )
}

pub const TRIAL_PERM_DIALOG: (Page, usize) = (Page::Dictation, 99);

fn start_trial_or_prompt_permission(s: Studio) {
    if !s.preview
        && (crate::onboarding::microphone_permission_denied()
            || !crate::onboarding::mac_perm::accessibility_granted())
    {
        s.modal.set(Some(TRIAL_PERM_DIALOG));
        return;
    }
    s.trying.set(true);
}

pub fn trial_permission_dialog(s: Studio) -> View {
    let t = theme();
    let perm_tick = signal(0u64);
    let perm_gen = stored(0u64);
    effect(move || {
        let active = s.modal.get() == Some(TRIAL_PERM_DIALOG);
        let epoch = perm_gen.get().wrapping_add(1);
        perm_gen.replace(epoch);
        if !active || s.preview {
            return;
        }
        spawn(async move {
            loop {
                timer(std::time::Duration::from_millis(900)).await;
                if perm_gen.get() != epoch || s.exiting.get() {
                    break;
                }
                if s.modal.try_get() != Some(Some(TRIAL_PERM_DIALOG)) {
                    break;
                }
                let mic_denied = crate::onboarding::microphone_permission_denied();
                let ax_missing = !crate::onboarding::mac_perm::accessibility_granted();
                if !mic_denied && !ax_missing {
                    let _ = s.modal.try_set(None);
                    let _ = s.trying.try_set(true);
                    break;
                }
                if let Some(cur) = perm_tick.try_get() {
                    let _ = perm_tick.try_set(cur.wrapping_add(1));
                } else {
                    break;
                }
            }
        });
    });
    view().child(dynamic(move || {
        let _ = perm_tick.get();
        let mic_denied = crate::onboarding::microphone_permission_denied();
        let ax_missing = !crate::onboarding::mac_perm::accessibility_granted();
        view()
            .child(
                view()
                    .p(px(20.))
                    .gap(px(14.))
                    .child(
                        line(
                            "开始试说前，请先授予以下系统权限：",
                            13.,
                            t.muted,
                        )
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                    )
                    .when(mic_denied, |v| {
                        v.child(crate::onboarding::permission_callout(
                            true,
                            "麦克风权限已被拒绝",
                            "系统已阻止访问麦克风，无法收音试说。请在系统隐私设置中允许说吧!访问麦克风。",
                            "打开系统设置",
                            move || {
                                crate::onboarding::mac_perm::spawn_grant_permission(
                                    s,
                                    crate::onboarding::mac_perm::MacPermKind::Microphone,
                                );
                            },
                        ))
                    })
                    .when(ax_missing, |v| {
                        v.child(crate::onboarding::permission_callout(
                            false,
                            "缺少「辅助功能」权限",
                            "用于在试说与日常听写时将识别结果自动输入到当前光标处。",
                            "授予权限",
                            move || {
                                crate::onboarding::mac_perm::spawn_grant_permission(
                                    s,
                                    crate::onboarding::mac_perm::MacPermKind::Accessibility,
                                );
                            },
                        ))
                    }),
            )
            .child(
                view()
                    .px(px(20.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("关闭", false, move || s.modal.set(None)).h(px(26.))),
            )
    }))
}

fn bubble(s: Studio) -> View {
    let t = theme();
    action("点这里试说一句", move || start_trial_or_prompt_permission(s))
        .absolute()
        .left(px(14.))
        .top(px(-32.))
        .h(px(24.))
        .px(px(11.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.soft_border))
        .bg(t.overlay_bg())
        .shadow(control_shadow())
        .hover(move |v| {
            v.border_color(rgb(t.accent))
                .translate_y(px(-1.))
                .bg(t.overlay_bg())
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
                .bg(t.overlay_bg()),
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
        .bg(t.surface_bg())
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(t.edge))
        .transition_colors()
        .duration(duration(150.))
        .when(
            !live && s.page.get() != Page::Assistant && s.layout.get() != Layout::Pro,
            |v| {
                v.cursor_pointer()
                    .label(crate::i18n::t("现场试说").into_owned())
                    .on_press(move || start_trial_or_prompt_permission(s))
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
                .child(glyph(SEND, on_accent(), 15.)),
        )
}

fn output_text(clock: AnimatedValue, delivered: AnimatedNode, phrase: &str, period: f32) -> View {
    let width = measure_text(&format!("13px {FONT}"), &crate::i18n::t(phrase)).0;
    let blink = clock.modulo(period).interpolate(
        &[0., period * 0.499, period * 0.5, period],
        &[1., 1., 0., 0.],
    );
    view()
        .flex_1()
        .relative()
        .justify_center()
        .child(
            line(phrase, 13., theme().fg)
                .truncate()
                .bind_opacity(&delivered),
        )
        .child(
            view()
                .absolute()
                .left(px(1.))
                .w(px(2.))
                .h(px(15.))
                .bg(rgb(accent()))
                .bind_opacity(&blink)
                .bind_translate_x(&delivered.mul(width)),
        )
}

fn speech_overlay(clock: AnimatedValue, say: &str) -> View {
    let t = theme();
    let show = clock.interpolate(
        &[0., 19., 20., 22., 55., 56., 59., 100.],
        &[0., 0., 0.9, 1., 1., 0.2, 0., 0.],
    );
    let rise = clock.interpolate(&[0., 19., 20., 22., 100.], &[10., 10., 1., 0., 0.]);
    view()
        .absolute()
        .inset(px(0.))
        .pointer_events(PointerEvents::None)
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
                        .bg(t.overlay_bg())
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bind_opacity(&show)
                        .bind_translate_y(&rise)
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
        )
}

fn spoken(
    s: Studio,
    clock: AnimatedValue,
    tab: usize,
    shake: bool,
    direct: bool,
    rapid: Option<u8>,
) -> View {
    let ball = tab == 2 && !direct;
    let end = if ball { 54. } else { 66. };
    let delivered = clock.interpolate(&[0., end - 0.1, end, 100.], &[0., 0., 1., 1.]);
    let phrase = crate::i18n::t(PHRASE);
    view()
        .w_full()
        .h_full()
        .child(
            demo_field(s, if direct { 0 } else { tab }, false)
                .child(output_text(
                    clock,
                    delivered.clone(),
                    &phrase,
                    if ball { 20. } else { 12.5 },
                ))
                .child(send(delivered)),
        )
        .when(!ball, |v| {
            v.when(!direct, |v| v.child(shortcut(s, clock, false)))
                .child(speech_overlay(clock, &phrase))
        })
        .when(ball, |v| {
            v.child(
                orb(clock, shake)
                    .absolute()
                    .left(px(230.))
                    .top(px(60.))
                    .pointer_events(PointerEvents::None),
            )
        })
        .when(tab == 2, |v| v.child(cursor(clock, shake, direct, rapid)))
}

// 每段文字的位置只由前面已删去或替换的字宽决定，动画期间不触发布局重排。
fn polished(s: Studio, clock: AnimatedValue) -> View {
    let t = theme();
    let mut x = 0.;
    let mut shift = clock.mul(0.);
    let mut spans = Vec::new();
    let locale = s.prefs.with(|p| crate::i18n::resolve(&p.ui_locale));
    let parts: &[(&str, &str, f32)] = match locale {
        crate::i18n::Locale::En => &[
            ("Um, so ", "", 13.),
            ("let's meet tomorrow ", "", 0.),
            ("uh like ", "", 22.),
            ("around 3", "", 0.),
            ("ish for a sync", " for a meeting", 31.),
            (", ", "", 0.),
            ("maybe?", "sound good?", 41.),
        ],
        crate::i18n::Locale::ZhHant => &[
            ("嗯那個，", "", 13.),
            ("我們明天下午", "", 0.),
            ("呃大概", "", 22.),
            ("三點", "", 0.),
            ("左右開個會吧", "開會", 31.),
            ("，你看", "", 0.),
            ("行不行啊", "可以嗎？", 41.),
        ],
        crate::i18n::Locale::ZhHans => &[
            ("嗯那个，", "", 13.),
            ("我们明天下午", "", 0.),
            ("呃大概", "", 22.),
            ("三点", "", 0.),
            ("左右开个会吧", "开会", 31.),
            ("，你看", "", 0.),
            ("行不行啊", "可以吗？", 41.),
        ],
    };
    let approx_w = |text: &str| -> f32 {
        text.chars()
            .map(|c| if c.is_ascii() { 6.8 } else { 13.0 })
            .sum()
    };
    for &(old, new, start) in parts {
        let width = approx_w(old);
        let mut block = view()
            .absolute()
            .left(px(x))
            .bind_translate_x(&shift)
            .child(raw_line(old, 13., t.fg));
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
                        .child(raw_line(new, 13., t.fg).bind_color(&clock.interpolate_colors(
                            &[0., start + 13., start + 27., 100.],
                            &[rgb(t.accent), rgb(t.accent), rgb(t.fg), rgb(t.fg)],
                        ))),
                );
            }
            shift = shift
                .add(&gone.mul(-width))
                .add(&show.mul(approx_w(new)));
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

pub fn live_capsule(s: Studio) -> View {
    let t = theme();
    let processing = matches!(s.busy.get(), Some((_, Activity::Processing)));
    let shell = view().items_center();
    let capsule = view()
        .h(px(32.))
        .rounded_full()
        .border_1()
        .border_color(rgb(t.edge))
        .bg(t.surface_bg())
        .items_center()
        .justify_center();
    if processing {
        let clock = timeline(s, 1000., 45.);
        return shell.child(
            capsule.w(px(96.)).flex_row().gap(px(4.)).children(
                ["识别", "处理", "规则", "输出"]
                    .into_iter()
                    .enumerate()
                    .map(move |(i, label)| {
                        dynamic(move || {
                            let step = match s.stage.get() {
                                engine::Stage::Smart => engine::Stage::Process as usize,
                                stage => stage as usize,
                            };
                            view()
                                .label(label)
                                .rounded_full()
                                .w(px(15.))
                                .h(px(4.))
                                .bg(if i <= step { rgb(t.accent) } else { t.strong_bg() })
                                .when(i == step, |v| {
                                    v.bind_opacity(
                                        &clock.interpolate(&[0., 50., 100.], &[0.5, 1., 0.5]),
                                    )
                                })
                        })
                    }),
            ),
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
fn live_scene(s: Studio, tab: usize, clock: AnimatedValue, shake: bool, direct: bool) -> View {
    let t = theme();
    let inline_busy = move || {
        s.busy.get().is_some_and(|v| v.0 == Page::Dictation) && s.output.get().is_none()
    };
    let dictating = move || {
        s.busy.get().is_some_and(|v| v.0 == Page::Dictation)
            || crate::orb::is_session_active()
            || crate::orb::is_armed()
    };
    let text = s.draft.text;
    let external = s.output.get_untracked().is_some();
    let prompt = shortcuts::prompt(s);
    let hint = match tab {
        1 => format!("{prompt}，带口头语随口说一句试试润色…"),
        2 if s.prefs.with(|p| p.mouse_gesture.rapid && !p.mouse_gesture.shake) => {
            format!("左键快速连击 {} 次…", s.prefs.with(|p| p.mouse_gesture.count))
        }
        2 if direct => "快速左右晃动鼠标直接开始说话…".to_owned(),
        2 if shake => "晃动鼠标唤出悬浮球，点击开始说话…".to_owned(),
        2 => "点桌面悬浮球开始说话…".to_owned(),
        _ => format!("{prompt}，直接开始说话…"),
    };
    let exit = move || {
        if !dictating() {
            s.trying.set(false);
            s.draft.text.set(String::new());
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
            demo_field(s, if direct { 0 } else { tab }, true)
                .child(
                    nsh_core::element::input()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .font_family(FONT)
                        .text_size(px(13.))
                        .text_color(rgb(t.fg))
                        .label(crate::i18n::t("现场试说").into_owned())
                        .placeholder(crate::i18n::t(&hint).into_owned())
                        .auto_focus(!s.preview && !external)
                        .value(move || text.get())
                        .on_change(move |value: &str| text.set(value.into()))
                        .readonly(inline_busy)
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
                            .bg(if ready { rgb(accent()) } else { t.strong_bg() })
                            .child(glyph(SEND, if ready { on_accent() } else { t.faint }, 15.))
                    }))
                }),
        )
        .when(tab != 2, |v| v.child(shortcut(s, clock, true)))
        .child(when(inline_busy, move || {
            dynamic(move || live_capsule(s).absolute().top(px(118.)).w_full())
        }))
        .child(when(
            move || (tab == 0 || direct) && inline_busy() && s.partial.with(|v| !v.is_empty()),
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
                            .bg(t.overlay_bg())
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

pub fn trigger_guide(s: Studio, pending_caps: Signal<bool>) -> View {
    let t = theme();
    let phase = signal(1usize);
    let binding = computed(move || {
        if pending_caps.get() {
            crate::application::Binding {
                key: "capslock".into(),
                hold: false,
            }
        } else {
            s.prefs.with(|p| p.shortcuts.0[0].clone())
        }
    });
    let timer_gen = stored(0u64);
    cleanup(move || {
        timer_gen.replace(timer_gen.get().wrapping_add(1));
    });
    let active = demo_active(s.preview);
    effect(move || {
        let _ = binding.get();
        let epoch = timer_gen.get().wrapping_add(1);
        timer_gen.replace(epoch);
        #[cfg(windows)]
        if s.preview
            && let Some(frame) = screenshot::frame()
        {
            phase.set((1 + (frame / 25.) as usize) % 4);
            return;
        }
        if reduce_motion() || !active.get() {
            phase.set(2);
            return;
        }
        phase.set(1);
        spawn(async move {
            loop {
                timer(std::time::Duration::from_millis(1550)).await;
                if timer_gen.get() != epoch || s.exiting.get() {
                    break;
                }
                let Some(cur) = phase.try_get() else {
                    break;
                };
                if !phase.try_set((cur + 1) % 4) {
                    break;
                }
            }
        });
    });
    let pressed = computed(move || phase.get() == 1 || phase.get() == 2 && binding.get().hold);
    let lit = computed(move || matches!(phase.get(), 1 | 2));
    let caret = timeline(s, 950., 0.);
    let wave = timeline(s, 680., 50.);
    let cap = move || shortcuts::guide_key(&binding.get().key);
    let face = move || -> AdaptiveColor {
        if pressed.get() {
            rgb(t.control.bg).into()
        } else {
            t.surface_bg().into()
        }
    };
    view()
        .items_center()
        .gap(px(20.))
        .py(px(4.))
        .child(
            view()
                .w_full()
                .max_w(px(440.))
                .h(px(40.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.line))
                .bg(t.surface_bg())
                .flex_row()
                .items_center()
                .pl(px(14.))
                .pr(px(3.))
                .gap(px(8.))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .child(dynamic(move || {
                            match phase.get() {
                                2 => line("下午三点开会，记得带…", 13., t.muted),
                                3 => line("下午三点开会，记得带周报。", 13., t.fg),
                                _ => line("光标所在输入框…", 13., t.faint),
                            }
                            .min_w(px(0.))
                            .truncate()
                        }))
                        .child(
                            view()
                                .ml(px(2.))
                                .w(px(1.5))
                                .h(px(13.))
                                .bg(rgb(t.accent))
                                .bind_opacity(
                                    &caret.interpolate(&[0., 49., 50., 100.], &[1., 1., 0., 0.]),
                                ),
                        ),
                )
                .child(
                    view()
                        .w(px(32.))
                        .h(px(32.))
                        .rounded(px(4.))
                        .justify_center()
                        .items_center()
                        .bg(move || {
                            rgb(if phase.get() == 3 {
                                t.control.bg
                            } else {
                                t.line
                            })
                        })
                        .transition_colors()
                        .duration(duration(120.))
                        .child(dynamic(move || {
                            glyph(
                                SEND,
                                if phase.get() == 3 {
                                    t.control.fg
                                } else {
                                    t.faint
                                },
                                14.,
                            )
                        })),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(24.))
                .py(px(4.))
                .child(
                    view()
                        .rounded(px(8.))
                        .pb(px(3.))
                        .bg(move || {
                            rgb(if pressed.get() {
                                t.control.pressed
                            } else {
                                t.edge
                            })
                        })
                        .child(
                            action("切换演示步骤", move || {
                                phase.update(|p| *p = *p % 3 + 1)
                            })
                            .min_w(px(112.))
                            .px(px(18.))
                            .h(px(44.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(move || {
                                rgb(if pressed.get() { t.control.bg } else { t.edge })
                            })
                            .bg(face)
                            .hover(move |v| v.border_color(rgb(t.accent)))
                            .translate_y(move || -> DefiniteLength {
                                px(if pressed.get() { 2.5 } else { 0. }).into()
                            })
                            .duration(duration(110.))
                            .child(
                                text(move || crate::i18n::t(&cap()).into_owned())
                                    .font_family(FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.))
                                    .text_color(move || {
                                        rgb(if pressed.get() { t.control.fg } else { t.fg })
                                    }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .h(px(36.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(t.surface_bg())
                        .opacity(move || if lit.get() { 1_f32 } else { 0.24 })
                        .translate_y(move || -> DefiniteLength {
                            px(if lit.get() { 0. } else { 4. }).into()
                        })
                        .transition()
                        .duration(duration(200.))
                        .child(view().rounded_full().w(px(6.)).h(px(6.)).bg(rgb(t.accent)))
                        .child(view().flex_row().gap(px(3.)).items_center().children(
                            [8., 14., 16., 10., 15., 9.].into_iter().enumerate().map(
                                move |(i, h)| {
                                    let p = wave.add(100. - 110. * i as f32 / 6.8).modulo(100.);
                                    view()
                                        .w(px(2.5))
                                        .h(px(h))
                                        .bg(rgb(t.accent))
                                        .rounded_full()
                                        .bind_transform(
                                            TransformKind::ScaleY,
                                            &p.interpolate(
                                                &[0., 12.5, 25., 37.5, 50., 62.5, 75., 87.5, 100.],
                                                &[
                                                    0.32, 0.41, 0.66, 0.91, 1., 0.91, 0.66, 0.41,
                                                    0.32,
                                                ],
                                            ),
                                        )
                                },
                            ),
                        ))
                        .child(line("聆听中", 12., t.muted).font_weight(FontWeight::MEDIUM)),
                ),
        )
        .child(dynamic(move || {
            let hold = binding.get().hold;
            let active = phase.get();
            let first = format!("{} {}", if hold { "按住" } else { "按一下" }, cap());
            view()
                .flex_row()
                .items_center()
                .justify_center()
                .flex_wrap()
                .gap_x(px(24.))
                .gap_y(px(8.))
                .children(
                    [
                        first.as_str(),
                        if hold {
                            "说话，松开结束"
                        } else {
                            "说话，再按一下结束"
                        },
                        "文字直接输入",
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let on = i + 1 == active;
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                view()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded_full()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(if on { t.control.bg } else { t.line }))
                                    .child(
                                        line(
                                            (i + 1).to_string(),
                                            10.,
                                            if on { t.control.fg } else { t.muted },
                                        )
                                        .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(
                                line(label, 12., if on { t.accent } else { t.muted })
                                    .when(on, |v| v.font_weight(FontWeight::SEMIBOLD)),
                            )
                    }),
                )
        }))
}

fn demo_stage(pro: bool, layout: Signal<(f32, f32)>) -> View {
    view()
        .w_full()
        .h(px(if pro { 204. } else { 292. }))
        .items_center()
        .relative()
        .on_layout(move |b: &Bounds<Points>| {
            let w = b.size.width.0;
            if w <= 0. {
                return;
            }
            layout.set(if pro {
                (
                    if w > 470. {
                        1.
                    } else if w > 400. {
                        0.84
                    } else {
                        0.72
                    },
                    10.,
                )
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
}

pub fn scene(s: Studio, section_id: impl Fn() -> usize + 'static) -> AnyElement {
    let layout = signal((1., 44.));
    let pro = s.layout.get_untracked() == Layout::Pro;
    let filled = computed(move || s.draft.text.with(|v| !v.trim().is_empty()));
    demo_stage(pro, layout)
        .child(cross_slide(
            true,
            section_id,
            |old, new| SlideMotion::Horizontal(new > old),
            move |section| {
                let tab = section.min(2);
                let (shake, direct, rapid) = {
                    let settings = s.prefs.with(|p| p.mouse_gesture);
                    let shake = if pro {
                        section == 6
                    } else {
                        tab == 2 && settings.shake
                    };
                    let rapid =
                        tab == 2 && (!pro || section == 6) && !settings.shake && settings.rapid;
                    (
                        shake || rapid,
                        (shake || rapid) && settings.direct,
                        rapid.then_some(settings.count),
                    )
                };
                // 对齐主分支 FeatureDemo.tsx：仅用户主动进入试说态时切换为 LiveScene，外部听写不劫持右侧演示区。
                let live = !pro && s.trying.get();
                let clock = if live {
                    let clock = animated_value(0.);
                    effect(move || {
                        clock.set(
                            if matches!(s.busy.get(), Some((Page::Dictation, Activity::Processing)))
                            {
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
                    timeline(
                        s,
                        if direct {
                            8000.
                        } else {
                            [8000., 6500., 5000.][tab]
                        },
                        [50., 82., 37.][tab],
                    )
                };
                let field = if live {
                    live_scene(s, tab, clock, shake, direct)
                } else if tab == 1 {
                    polished(s, clock)
                } else {
                    spoken(s, clock, tab, shake, direct, rapid)
                };
                let first = shortcuts::prompt(s);
                let end = if shortcuts::hold(s) {
                    "说话，松开结束"
                } else {
                    "说话，再按一下结束"
                };
                let clicks = rapid
                    .map(|n| format!("左键连击 {n} 次"))
                    .unwrap_or_default();
                let labels = match tab {
                    2 if rapid.is_some() && direct => {
                        [&clicks[..], "说话，再次连击", "文字出现在输入框"]
                    }
                    2 if rapid.is_some() => [&clicks[..], "点球说话，再点一下", "文字出现在输入框"],
                    1 if live => [first.as_str(), end, "润色后的文字出现在框内"],
                    1 => ["口语原话", "删掉口头语、改写措辞", "整理好的文字"],
                    2 if direct => ["晃动鼠标", "说话", "文字出现在输入框"],
                    2 if shake => [
                        "晃动鼠标，点出现的悬浮球",
                        "说话，再点一下",
                        "文字出现在输入框",
                    ],
                    2 => ["点悬浮球", "说话，再点一下", "文字出现在输入框"],
                    _ => [first.as_str(), end, "文字出现在输入框"],
                };
                let labels = labels.map(str::to_owned);
                view()
                    .w_full()
                        .h_full()
                        .items_center()
                        .child(
                            view()
                                .absolute()
                                .top(move || Length::from(px(layout.get().1)))
                                .w(px(440.))
                                .h(px(160.))
                                .scale(move || layout.get().0)
                                .transform_origin(nsh_core::TransformOrigin {
                                    y: px(0.).into(),
                                    ..Default::default()
                                })
                                .child(field),
                        )
                        .child({
                            let initial_seq = s.message_seq.get_untracked();
                            let initial_msg = stored(s.message.get_untracked());
                            let changed = stored(false);
                            dynamic(move || {
                                if !live {
                                    return view().into_element();
                                }
                                let seq = s.message_seq.get();
                                let msg = s.message.get();
                                if !changed.get() {
                                    if seq == initial_seq
                                        && initial_msg.with(|prev| prev == &msg)
                                    {
                                        return view().into_element();
                                    }
                                    changed.replace(true);
                                }
                                if msg.trim().is_empty() {
                                    return view().into_element();
                                }
                                let is_err = match s.toast_tone.get() {
                                    Some((ref m, crate::state::ToastTone::Err)) if m == &msg => {
                                        true
                                    }
                                    Some((ref m, crate::state::ToastTone::Info)) if m == &msg => {
                                        false
                                    }
                                    _ => crate::workspace::is_error_toast(&msg),
                                };
                                if !is_err {
                                    return view().into_element();
                                }
                                let (scale, y) = layout.get();
                                view()
                                    .absolute()
                                    .top(px(y + 160. * scale + 6.))
                                    .max_w(px(360.))
                                    .px(px(10.))
                                    .role(AccessibilityRole::Alert)
                                    .child(
                                        line(msg, 12., theme().err)
                                            .line_height(nsh_core::LineHeight::Multiple(1.5))
                                            .text_center(),
                                    )
                                    .into_element()
                            })
                        })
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
                                        if direct { 0 } else { tab },
                                        layout.get().0 <= 1.,
                                        current,
                                    )
                                }))
                                .absolute()
                                .bottom(px(12.))
                                .flex_none()
                                .scale(move || {
                                    let s = layout.get().0;
                                    if s < 1. { s } else { 1. }
                                }),
                        )
                        .bg(if pro {
                            theme().canvas_bg()
                        } else {
                            theme().stage_bg()
                        })
            },
        ))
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
                    crate::i18n::t(&s.status.get()).into_owned()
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

const SCRIPT: [(&str, &str, &str); 4] = [
    (
        "嗨，很高兴认识你，这是实时字幕的预览效果。",
        "嗨，很高興認識你，這是即時字幕的預覽效果。",
        "Hi, nice to meet you — this is a preview of the live captions.",
    ),
    (
        "你可以在这里调整字体、颜色、位置和动画，所见即所得。",
        "你可以在這裡調整字型、顏色、位置與動畫，所見即所得。",
        "You can adjust the font, color, position and animation here, and see the result instantly.",
    ),
    (
        "开启字幕翻译后，识别到的内容会实时翻译成你选择的语言。",
        "開啟字幕翻譯後，辨識到的內容會即時翻譯成你選擇的語言。",
        "Once translation is turned on, recognized speech is translated into your chosen language in real time.",
    ),
    (
        "调整满意后，点击开始字幕就可以正式使用啦。",
        "調整滿意後，點擊開始字幕就可以正式使用囉。",
        "Once you're happy with the look, just click Start Captions to begin using it.",
    ),
];

pub fn caption_style(s: Studio) -> application::CaptionStyle {
    let mut style = s.prefs.with(|p| p.style.clone());
    if s.interpreting.sync.get() {
        style.translate = true;
    }
    style
}

/// 确定性时间轴字幕预览帧（4 句循环、滚动累积、原文/译文独立速率与 260ms 译文延迟），
/// 供桌面字幕浮窗预览与 Spout2 预览共用，避免未开启预览时后台空转。
pub fn subtitle_preview_frame_at(
    elapsed_ms: u64,
    style: &application::CaptionStyle,
    filter: &application::local_rules_schema::SubtitleFilterConfig,
    locale: crate::i18n::Locale,
) -> (String, String) {
    let lines = if style.scroll == 1 {
        (style.lines.max(1) as usize).min(SCRIPT.len())
    } else {
        1
    };
    let english = locale == crate::i18n::Locale::En;
    let (original_ms, translation_ms) = if english { (26u64, 60u64) } else { (60u64, 26u64) };
    let script = SCRIPT.map(|(zh, hant, en)| match locale {
        crate::i18n::Locale::En => (en, zh),
        crate::i18n::Locale::ZhHant => (hant, en),
        crate::i18n::Locale::ZhHans => (zh, en),
    });
    let spans = script.map(|(first, second)| {
        let original = first.chars().count() as u64 * original_ms;
        let translated = if style.translate {
            second.chars().count() as u64 * translation_ms + 260
        } else {
            0
        };
        original.max(translated) + 900
    });
    let cycle = (spans.iter().sum::<u64>() + 2100).max(1);
    let mut ms = elapsed_ms % cycle;
    let mut index = 0usize;
    while index + 1 < script.len() && ms >= spans[index] {
        ms -= spans[index];
        index += 1;
    }
    let build = |is_translation: bool| -> String {
        if is_translation && !style.translate {
            return String::new();
        }
        let part = |(first, second): (&'static str, &'static str)| {
            if is_translation { second } else { first }
        };
        let sentence = part(script[index]);
        let count = if is_translation {
            if ms < 260 {
                1
            } else {
                (ms - 260) / translation_ms + 1
            }
        } else {
            ms / original_ms + 1
        };
        let current: String = sentence.chars().take(count as usize).collect();
        let combined = script[index.saturating_sub(lines - 1)..index]
            .iter()
            .copied()
            .map(part)
            .chain(std::iter::once(current.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        // 样式预览显式传入 partial=false，避免敏感词 holdback 暂扣尾部字符导致闪烁。
        application::caption_text(&combined, filter, !is_translation, false).unwrap_or(combined)
    };
    (build(false), build(true))
}

pub fn subtitle_sample(s: Studio) -> [Signal<String>; 2] {
    let source = signal(String::new());
    let translation = signal(String::new());
    let filter = s.prefs.with(|p| p.subtitle_filter.clone());
    let style = caption_style(s);
    let lines = if style.scroll == 1 {
        style.lines as usize
    } else {
        1
    };
    let locale = s.prefs.with(|p| crate::i18n::resolve(&p.ui_locale));
    let english = locale == crate::i18n::Locale::En;
    let (original_ms, translation_ms) = if english { (26, 60) } else { (60, 26) };
    let script = SCRIPT.map(|(zh, hant, en)| match locale {
        crate::i18n::Locale::En => (en, zh),
        crate::i18n::Locale::ZhHant => (hant, en),
        crate::i18n::Locale::ZhHans => (zh, en),
    });
    let spans = script.map(|(first, second)| {
        let original = first.chars().count() as u64 * original_ms;
        let translated = if style.translate {
            second.chars().count() as u64 * translation_ms + 260
        } else {
            0
        };
        original.max(translated) + 900
    });
    let cycle = spans.iter().sum::<u64>() + 2100;
    let update = move |elapsed: u64| {
        let mut ms = elapsed % cycle;
        let mut index = 0;
        while index + 1 < script.len() && ms >= spans[index] {
            ms -= spans[index];
            index += 1
        }
        for (i, signal) in [source, translation].into_iter().enumerate() {
            if i == 1 && !style.translate {
                continue;
            }
            let part = |(zh, en): (&'static str, &'static str)| if i == 0 { zh } else { en };
            let sentence = part(script[index]);
            let count = if i == 0 {
                ms / original_ms
            } else {
                ms.saturating_sub(260) / translation_ms
            };
            let current = sentence
                .chars()
                .take(count as usize + 1)
                .collect::<String>();
            let current = script[index.saturating_sub(lines - 1)..index]
                .iter()
                .copied()
                .map(part)
                .chain(std::iter::once(current.as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            // 样式预览显式传入 partial=false，避免敏感词 holdback 暂扣尾部字符导致闪烁。
            match application::caption_text(&current, &filter, i == 0, false) {
                Ok(text) => signal.set(text),
                Err(message) => s.message.set(message),
            }
        }
    };
    #[cfg(windows)]
    if s.preview
        && let Some(frame) = screenshot::frame()
    {
        update((cycle as f32 * frame / 100.) as u64);
        return [source, translation];
    }
    let active = demo_active(s.preview);
    effect(move || {
        if reduce_motion() || !active.get() {
            update(spans[0] - 1);
            return;
        }
        let start = std::time::Instant::now();
        let tick = update.clone();
        tick(0);
        set_interval(
            std::time::Duration::from_millis(if style.translate { 26 } else { original_ms }),
            move || tick(start.elapsed().as_millis() as u64),
        );
    });
    [source, translation]
}

fn curve(index: usize) -> Easing {
    match index {
        1 => Easing::Bezier(0.42, 0., 0.58, 1.),
        2 => Easing::Linear,
        3 => Easing::Bezier(0.42, 0., 1., 1.),
        _ => Easing::Bezier(0., 0., 0.58, 1.),
    }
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
        let flow = (font_size * 1.38).round() * lines as f32;
        let height = flow
            + 28.
            + if style.translate && !style.translation_only {
                flow + 30.
            } else {
                0.
            };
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

    pub fn surface(&self, s: Studio, [source, translation]: [Signal<String>; 2]) -> View {
        let style = caption_style(s);
        if !style.translate {
            return self.block(s, source, false);
        }
        if style.translation_only {
            return self.block(s, translation, false);
        }
        let original = self.block(s, source, false);
        let translated = self.block(s, translation, true);
        view()
            .w(px(self.width))
            .h(px(self.height))
            .gap(px(10.))
            .children(if !style.source_first {
                [translated, original]
            } else {
                [original, translated]
            })
    }

    fn block(&self, s: Studio, phrase: Signal<String>, translated: bool) -> View {
        let style = caption_style(s);
        let family = if style.font.trim().is_empty() {
            FONT.to_owned()
        } else {
            style.font
        };
        let size = self.font_size;
        let font = format!("600 {size}px {family}");
        let width = self.width;
        // 单行原文与译文统一按实际宽度平滑左滚，不再对译文采用 1450ms 分页跳切（对齐 SubtitleLivePreview.tsx）。
        let measured = computed(move || measure_text(&font, &phrase.get()).0);
        let offset = animated_value(0.);
        let initialized = stored(false);
        if self.lines == 1 {
            effect(move || {
                let gap = width - 46. - measured.get();
                let x = if gap < 0. { gap } else { gap * 0.5 };
                if initialized.replace(true) && style.motion && !reduce_motion() {
                    let _ = offset.timing(x, style.motion_ms as f32, curve(style.motion_curve));
                } else {
                    offset.set(x)
                }
            });
        }
        // 新增字（<= 10 字）触发增量淡入动画，与正式版 SubtitleLivePreview.tsx 对齐。
        let split_text = signal((String::new(), String::new()));
        let delta_alpha = animated_value(1.);
        let prev_text = stored(String::new());
        let fade_enabled = style.fade && !reduce_motion();
        let fade_ms = style.fade_ms;
        let fade_curve = style.fade_curve;
        effect(move || {
            let next = phrase.get();
            let old = prev_text.replace(next.clone());
            if fade_enabled
                && !old.is_empty()
                && next.starts_with(&old)
                && next.len() > old.len()
            {
                let added = &next[old.len()..];
                if added.chars().count() <= 10 {
                    split_text.set((old, added.to_owned()));
                    delta_alpha.set(0.);
                    let _ = delta_alpha.timing(1., fade_ms as f32, curve(fade_curve));
                    return;
                }
            }
            split_text.set((next, String::new()));
            delta_alpha.set(1.);
        });
        let ink = style.ink;
        let back = (style.back << 8) | ((style.opacity * 255 + 50) / 100) as u32;
        let count = self.lines as f32;
        let family_tail = family.clone();
        view()
            .w(px(width))
            .h(px(
                (size * 1.38).round() * count + if translated { 20. } else { 28. }
            ))
            .flex_none()
            .opacity(move || {
                if phrase.with(|v| v.is_empty()) {
                    0f32
                } else if translated {
                    0.92
                } else {
                    1.
                }
            })
            .border_1()
            .border_color(rgba(if translated { 0xffffff1a } else { 0xffffff14 }))
            .bg(rgba(back))
            .rounded(px(style.radius as f32))
            .justify_center()
            .px(px(22.))
            .overflow_hidden()
            .child(caption_motion(
                s,
                phrase,
                view()
                    .overflow_hidden()
                    .justify_end()
                    .when(count == 1., |v| v.items_start())
                    .child(if count == 1. {
                        view()
                            .flex_row()
                            .items_baseline()
                            .flex_none()
                            .w(move || Length::from(px(measured.get().ceil() + 6.)))
                            .bind_translate_x(&offset)
                            .child(
                                text(move || split_text.with(|(base, _)| base.clone()))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .font_family(family)
                                    .text_size(px(size))
                                    .line_height(nsh_core::LineHeight::Multiple(1.38))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ink)),
                            )
                            .child(
                                text(move || split_text.with(|(_, tail)| tail.clone()))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .font_family(family_tail)
                                    .text_size(px(size))
                                    .line_height(nsh_core::LineHeight::Multiple(1.38))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ink))
                                    .bind_opacity(&delta_alpha),
                            )
                            .into_element()
                    } else {
                        text(move || phrase.get())
                            .flex_none()
                            .w_full()
                            .text_center()
                            .font_family(family)
                            .text_size(px(size))
                            .line_height(nsh_core::LineHeight::Multiple(1.38))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .into_element()
                    }),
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
            let _ = shift.timing(0., style.motion_ms as f32, curve(style.motion_curve));
        }
        if style.fade {
            alpha.set(0.);
            let _ = alpha.timing(1., style.fade_ms as f32, curve(style.fade_curve));
        }
    });
    v.bind_translate_y(&shift).bind_opacity(&alpha)
}
pub fn subtitles(s: Studio) -> View {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // 隐藏预览固定逻辑屏幕，避免本机显示器比例改变同一基准图。
    let monitor = (!s.preview)
        .then(desk::window_state)
        .flatten()
        .and_then(|w| w.display)
        .and_then(desk::display)
        .map(|monitor| monitor.bounds.size)
        .unwrap_or_else(|| nsh_core::geometry::size(px(1920.), px(1080.)));
    let ratio = monitor.width.0 / monitor.height.0;
    let frame = CaptionFrame::new(&caption_style(s), monitor.width.0, monitor.height.0);
    let scale = signal(0.35);
    let running =
        s.busy.get() == Some((Page::Captions, Activity::Mic)) || s.interpreting.sync.get();
    let floating = s.floating.get();
    let backdrop = include_bytes!("../../shared/subtitle-preview-backdrop.webp");
    let src = format!("data:image/webp;base64,{}", STANDARD.encode(backdrop));
    let stage = view()
        .relative()
        .w_full()
        .max_w(px(640f32.min((window().height.0 * 0.68).min(420.) * ratio)))
        .aspect_ratio(ratio)
        .rounded(px(10.))
        .bg(rgb(0x0f172a))
        .overflow_hidden()
        .shadow(stage_shadow())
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
                    .child(
                        view()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(REC))
                            .bind_opacity(
                                &timeline(s, 2000., 0.)
                                    .interpolate(&[0., 50., 100.], &[1., 0.5, 1.]),
                            ),
                    )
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
                [s.live_caption, s.translated]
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
            view()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .justify_center()
                .child({
                    let live_running = move || {
                        s.busy.get() == Some((Page::Captions, Activity::Mic))
                            || s.interpreting.sync.get()
                    };
                    fitted_segments_with(
                        &["快速预览", "真实预览"],
                        move || {
                            if live_running() {
                                1
                            } else {
                                usize::from(s.floating.get())
                            }
                        },
                        move |idx| s.floating.set(idx == 1),
                        move |idx| idx == 0 && live_running(),
                        |_| None,
                    )
                })
                .child(when(
                    move || s.has_live_captions(),
                    move || {
                        view()
                            .flex_row()
                            .gap(px(6.))
                            .items_center()
                            .child(crate::timeline::exports(s, true, true))
                    },
                )),
        )
}

pub fn assistant(s: Studio, id: usize) -> View {
    let shortcut_label = computed(move || shortcuts::assistant_label(s, id));
    let hold = computed(move || s.prefs.with(|p| p.assistant_holds[id]));
    view().child(dynamic(move || {
        let key = shortcut_label.get().unwrap_or_else(|| "快捷键".into());
        let external = delivery::Origin::Assistant(id).enabled(s);
        let automatic = external;
        let hold_mode = hold.get();
        untracked(|| assistant_scene(s, id, &key, external, automatic, hold_mode))
    }))
}

fn assistant_scene(
    s: Studio,
    id: usize,
    key: &str,
    external: bool,
    automatic: bool,
    hold: bool,
) -> View {
    let t = theme();
    let clock = timeline(s, 8000., 85.);
    let say = ["明天下午把方案发你", "改得正式一点", "这段代码在做什么？"][id];
    let press = if hold {
        format!("按住 {key}")
    } else {
        format!("按一下 {key}")
    };
    let edit = if external || key == "快捷键" {
        format!("选中文字，{press}")
    } else {
        format!("粘贴原文，{press}")
    };
    let automatic = automatic || key == "快捷键";
    let labels = match id {
        1 => [
            edit.as_str(),
            if hold {
                "说出修改要求，松开结束"
            } else {
                "说出修改要求，再按一下结束"
            },
            if automatic {
                "原文被替换"
            } else {
                "提交后查看改写"
            },
        ],
        2 => [
            press.as_str(),
            if hold {
                "说出问题，松开结束"
            } else {
                "说出问题，再按一下结束"
            },
            "回答浮在旁边",
        ],
        _ => [
            press.as_str(),
            if hold {
                "说话，松开结束"
            } else {
                "说话，再按一下结束"
            },
            if automatic {
                "译文出现在输入框"
            } else {
                "提交后查看译文"
            },
        ],
    };
    let done = clock.interpolate(&[0., 65.9, 66., 100.], &[0., 0., 1., 1.]);
    let answer = clock.interpolate(&[0., 63., 65., 67., 100.], &[0., 0., 0.88, 1., 1.]);
    let pro = s.layout.get_untracked() == Layout::Pro;
    let layout = signal((1., 10.));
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
                    .bg(t.surface_bg())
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
                    .bg(t.overlay_bg())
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
            output_text(
                clock,
                done.clone(),
                "I'll send you the proposal tomorrow afternoon.",
                12.5,
            )
        };
        demo_field(s, 0, false).child(content).child(send(done))
    };
    let labels = labels.map(str::to_owned);
    let compact = computed(move || pro || layout.get().0 <= 1.);
    demo_stage(pro, layout)
        .child(
            view()
                .absolute()
                .top(move || Length::from(px(layout.get().1)))
                .w(px(440.))
                .h(px(160.))
                .scale(move || layout.get().0)
                .transform_origin(nsh_core::TransformOrigin {
                    y: px(0.).into(),
                    ..Default::default()
                })
                .child(field)
                .child(shortcut(s, clock, false))
                .child(speech_overlay(clock, say)),
        )
        .child(dynamic(move || {
            let small = compact.get();
            let font = if small { 12. } else { 13. };
            let label_width = labels
                .iter()
                .map(|v| measure_text(&format!("{font}px {FONT}"), &crate::i18n::t(v)).0 + 24.)
                .sum::<f32>()
                + if small { 32. } else { 48. };
            view()
                .absolute()
                .bottom(px(if pro { 10. } else { 12. }))
                .w(px(label_width + 2.))
                .scale(move || (440. * layout.get().0 / (label_width + 2.)).min(1.))
                .child(steps(
                    clock,
                    labels.each_ref().map(String::as_str),
                    0,
                    small,
                    None,
                ))
        }))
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
                            crate::i18n::t(&format!(
                                "{} 字",
                                v.chars().filter(|c| !c.is_whitespace()).count()
                            ))
                            .into_owned()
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
    // 后台处理进度条在窗口可见但失焦时保持播放，仅隐藏或退到后台时才暂停。
    let clock = progress_timeline(s, 2500., 55.);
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
        .child(
            text(move || {
                let status = if label == "正在 AI 优化字幕…" {
                    s.status.get()
                } else if label == "正在整理会议纪要…" || s.file_busy.get().is_none() {
                    String::new()
                } else {
                    s.file_status.get()
                };
                if status.is_empty() || status == "正在转写" {
                    crate::i18n::t(label).into_owned()
                } else {
                    crate::i18n::t(&status).into_owned()
                }
            })
            .font_family(FONT)
            .text_size(px(13.))
            .text_color(rgb(t.muted)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_preview_reserves_both_tracks_and_keeps_the_anchor() {
        let mut style: application::CaptionStyle =
            serde_json::from_str(r#"{"offset":12,"size":26}"#).unwrap();
        assert!(!style.translate);
        let source = CaptionFrame::new(&style, 1920., 1080.);
        style.translate = true;
        let both = CaptionFrame::new(&style, 1920., 1080.);
        assert_eq!(both.top + both.height, source.top + source.height);
        assert_eq!(both.height, 2. * source.height + 2.);
        style.translation_only = true;
        let translation = CaptionFrame::new(&style, 1920., 1080.);
        assert_eq!(translation.height, source.height);
        assert_eq!(translation.top, source.top)
    }

    #[test]
    fn background_or_unfocused_window_pauses_demo_animation() {
        assert!(should_animate(true, Lifecycle::Background, None));
        assert!(should_animate(
            false,
            Lifecycle::Active,
            Some((true, true))
        ));
        assert!(!should_animate(
            false,
            Lifecycle::Active,
            Some((true, false))
        ));
        assert!(!should_animate(
            false,
            Lifecycle::Inactive,
            Some((true, false))
        ));
        assert!(!should_animate(
            false,
            Lifecycle::Active,
            Some((false, true))
        ));
        assert!(!should_animate(
            false,
            Lifecycle::Background,
            Some((true, true))
        ));
        assert!(!should_animate(false, Lifecycle::Active, None));
    }

    #[test]
    fn progress_animation_keeps_running_while_window_is_visible_but_unfocused() {
        assert!(should_animate_visible(
            false,
            Lifecycle::Active,
            Some((true, true))
        ));
        assert!(should_animate_visible(
            false,
            Lifecycle::Active,
            Some((true, false))
        ));
        assert!(should_animate_visible(
            false,
            Lifecycle::Inactive,
            Some((true, false))
        ));
        assert!(!should_animate_visible(
            false,
            Lifecycle::Active,
            Some((false, true))
        ));
        assert!(!should_animate_visible(
            false,
            Lifecycle::Background,
            Some((true, true))
        ));
        assert!(!should_animate_visible(false, Lifecycle::Active, None));
    }
}
