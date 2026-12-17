use super::*;
use Page::*;
use panels::{controls, primary, tabs};

pub fn workspace(s: Studio) -> View {
    on_key("mod+shift+m", move |_| s.prefs.update(|p| p.pro = !p.pro));
    on_key("mod+shift+d", move |_| {
        if !s.global_key.get_untracked() {
            toggle_dictation(s)
        }
    });
    on_key("mod+shift+h", move |_| s.go(History));
    for (key, page) in [
        ("mod+1", Dictation),
        ("mod+2", Captions),
        ("mod+3", Transcript),
        ("mod+4", Assistant),
        ("mod+,", Settings),
    ] {
        on_key(key, move |_| s.go(page));
    }
    view()
        .flex_1()
        .flex_col()
        .p_safe_area()
        .on_layout(move |bounds: &Bounds<Points>| s.width.set(bounds.size.width.0))
        .child(dynamic(move || {
            let t = theme();
            let mode = s.layout.get();
            let page = s.page.get();
            let tab = s.tab.get().min(tabs(page).len() - 1);
            let compact = mode == Layout::Single;
            let pro = mode == Layout::Pro;
            let work = matches!(page, Dictation | Captions | Transcript | Assistant);
            let show_split = !compact && !pro && work;
            let left = view()
                .flex_col()
                .gap(px(12.))
                .p(px(if compact { 16. } else { PAD }))
                .when(!pro, |v| v.child(heading(page.name())))
                .when(!pro && tabs(page).len() > 1, |v| {
                    v.child(segments(tabs(page), tab, move |i| {
                        s.panel.set(false);
                        s.tab.set(i)
                    }))
                })
                .child(controls(s, page, tab))
                .when(work && compact, |v| v.child(primary(s, page, tab)))
                .when(work && !show_split, |v| v.child(stage(s, page, true)));
            let inspector = view()
                .flex_col()
                .min_w(px(0.))
                .when(!show_split, |v| v.flex_1())
                .when(show_split, |v| {
                    v.flex_none()
                        .w(nsh_core::geometry::relative(0.42))
                        .min_w(px(326.))
                        .max_w(px(420.))
                })
                .when(pro, |v| {
                    v.child(
                        view()
                            .px(px(PAD))
                            .h(px(62.))
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(heading(tabs(page)[tab]))
                            .when(work, |v| v.child(primary(s, page, tab))),
                    )
                })
                .child(scroll().flex_1().child(left))
                .when(show_split, |v| {
                    v.child(view().px(px(PAD)).py(px(18.)).child(primary(s, page, tab)))
                });
            view()
                .flex_col()
                .flex_1()
                .bg(rgb(t.bg))
                .child(toolbar(s, page, mode))
                .child(notice(s))
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .min_h(px(0.))
                        .when(pro, |v| v.child(rail(s, page)).child(nodes(s, page, tab)))
                        .child(inspector)
                        .when(show_split, |v| {
                            v.child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .bg(rgb(t.stage))
                                    .border_l_1()
                                    .border_color(rgb(t.line))
                                    .child(
                                        scroll()
                                            .flex_1()
                                            .child(view().p(px(28.)).child(stage(s, page, false))),
                                    ),
                            )
                        }),
                )
        }))
}

fn notice(s: Studio) -> AnyElement {
    dynamic(move || {
        let t = theme();
        let message = s.message.get();
        let active = s.busy.get();
        view()
            .flex_col()
            .when(!message.is_empty(), |v| {
                v.child(
                    view()
                        .flex_row()
                        .items_center()
                        .px(px(16.))
                        .py(px(6.))
                        .gap(px(8.))
                        .child(line(message, 13., RED).flex_1())
                        .child(button("关闭", false, move || {
                            s.message.set(String::new())
                        })),
                )
            })
            .when_some(active, |v, (page, kind)| {
                v.child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .px(px(12.))
                        .bg(rgb(t.soft))
                        .child(button(page.name(), false, move || s.go(page)))
                        .child(
                            text(move || s.status.get())
                                .text_size(px(13.))
                                .text_color(rgb(t.fg)),
                        )
                        .child(
                            text(move || {
                                let secs = s.elapsed.get() / 1000;
                                format!("{:02}:{:02}", secs / 60, secs % 60)
                            })
                            .text_size(px(12.))
                            .text_color(rgb(t.muted)),
                        )
                        .child(view().flex_1())
                        .child(button(
                            if kind == Activity::Mic {
                                "结束"
                            } else {
                                "取消"
                            },
                            false,
                            move || s.stop(),
                        )),
                )
            })
    })
}

fn nav(s: Studio, p: Page, label: &str, active: bool, vertical: bool, small: bool) -> View {
    let t = theme();
    let color = if active { t.accent } else { t.muted };
    action(p.name(), move || s.go(p))
        .transition_colors()
        .border_1()
        .px(px(if small || vertical { 5. } else { 10. }))
        .gap(px(if vertical { 3. } else { 5. }))
        .when(vertical, |v| v.flex_col().w(px(48.)).h(px(46.)))
        .bg(rgb(if active { t.soft } else { t.bg }))
        .border_color(rgb(if active { t.soft } else { t.bg }))
        .when(!small, |v| {
            v.child(icon(p, color, if vertical { 17. } else { 14. }))
        })
        .child(line(label, if vertical { 11. } else { 12.5 }, color))
}

fn toolbar(s: Studio, page: Page, mode: Layout) -> View {
    let t = theme();
    let bar = desk::title_bar();
    let narrow = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    let compact = narrow || s.width.get() < 930.;
    let right = if cfg!(windows) {
        bar.right.0.max(138.)
    } else {
        bar.right.0
    };
    let navigation = || {
        view()
            .flex_row()
            .gap(px(3.))
            .items_center()
            .justify_center()
            .children(
                [
                    (Dictation, "语音输入", "听写"),
                    (Captions, "实时字幕", "字幕"),
                    (Transcript, "录音转写", "转写"),
                    (Assistant, "智能助手", "助手"),
                    (Settings, "设置", "设置"),
                ]
                .map(|(p, long, short)| {
                    nav(
                        s,
                        p,
                        if compact { short } else { long },
                        p == page || p == Settings && matches!(page, Lexicon | Models),
                        false,
                        compact,
                    )
                }),
            )
            .child(
                action("历史记录", move || s.go(History))
                    .tooltip(text("历史记录"))
                    .px(px(5.))
                    .child(icon(
                        History,
                        if page == History { t.accent } else { t.muted },
                        16.,
                    )),
            )
    };
    view()
        .flex_col()
        .flex_none()
        .border_b_1()
        .border_color(rgb(t.line))
        .when(is_desktop(), |v| {
            v.child(
                view()
                    .h(px(44.))
                    .pl(px(bar.left.0 + 16.))
                    .pr(px(right + 10.))
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .window_drag(true)
                    .child(icon(Dictation, t.accent, 18.))
                    .child(line("说吧！", 14., t.fg).font_weight(FontWeight::SEMIBOLD))
                    .child(line("测试版", 11., t.muted))
                    .child(view().flex_1())
                    .when(!pro && !narrow, |v| v.child(navigation()))
                    .child(view().flex_1())
                    .when(!narrow, |v| {
                        v.child(dynamic(move || {
                            let preferred = s.prefs.with(|p| p.pro);
                            button(
                                if pro {
                                    "简易模式"
                                } else if preferred {
                                    "已选专业"
                                } else {
                                    "专业模式"
                                },
                                false,
                                move || s.prefs.update(|p| p.pro = !preferred),
                            )
                            .tooltip(text(if preferred && !pro {
                                "加宽至 800 后恢复专业模式"
                            } else {
                                "切换模式 · Ctrl + Shift + M"
                            }))
                        }))
                    }),
            )
        })
        .when(narrow, |v| v.child(navigation().h(px(44.))))
}

fn rail(s: Studio, page: Page) -> View {
    let t = theme();
    let item = |(p, label)| nav(s, p, label, p == page, true, false);
    view()
        .flex_col()
        .flex_none()
        .w(px(60.))
        .border_r_1()
        .border_color(rgb(t.line))
        .py(px(10.))
        .child(
            scroll().flex_1().child(
                view()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .children(
                        [
                            (Dictation, "听写"),
                            (Assistant, "助手"),
                            (Captions, "字幕"),
                            (Transcript, "转写"),
                        ]
                        .map(item),
                    )
                    .child(view().w(px(24.)).h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                    .children([(Models, "模型"), (Lexicon, "词库")].map(item)),
            ),
        )
        .child(
            view()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .children([(History, "历史"), (Settings, "设置")].map(item)),
        )
}

fn nodes(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    view()
        .w(px(216.))
        .flex_none()
        .flex_col()
        .border_r_1()
        .border_color(rgb(t.line))
        .px(px(12.))
        .child(
            view()
                .h(px(62.))
                .px(px(10.))
                .justify_center()
                .child(line(page.name(), 14.5, t.fg).font_weight(FontWeight::SEMIBOLD)),
        )
        .children(tabs(page).iter().enumerate().map(|(i, label)| {
            let color = if i == tab { t.accent } else { t.fg };
            action(label, move || {
                s.tab.set(i);
                s.panel.set(false)
            })
            .justify_start()
            .gap(px(10.))
            .h(px(36.))
            .mb(px(4.))
            .when(i == tab, |v| v.bg(rgb(t.soft)))
            .child(icon(
                match *label {
                    "智能润色" | "会议纪要" => Assistant,
                    "悬浮球" | "基础" | "字幕样式" | "本地规则" => Settings,
                    "麦克风" | "会议录音" => Dictation,
                    "翻译输入" => Lexicon,
                    "关于" => Models,
                    _ => page,
                },
                color,
                15.,
            ))
            .child(line(*label, 13., color))
        }))
}

pub fn caption(s: Studio) -> View {
    let t = theme();
    let text = s.live_caption.get();
    let phrase = if text.is_empty() {
        "实时字幕".to_owned()
    } else {
        text
    };
    view()
        .flex_1()
        .min_h(px(96.))
        .rounded(px(8.))
        .bg(rgb(t.surface))
        .p(px(14.))
        .justify_center()
        .items_center()
        .child(
            line(
                phrase,
                [20., 25., 30.][s.prefs.with(|p| p.caption_size)],
                t.fg,
            )
            .font_weight(FontWeight::SEMIBOLD),
        )
}

fn stage(s: Studio, page: Page, inline: bool) -> View {
    let t = theme();
    let document = s.document(page);
    let doc = document.text;
    let label = match page {
        Assistant => "处理结果",
        Transcript => "转写结果",
        Captions => "字幕记录",
        _ => "试说区",
    };
    view()
        .flex_col()
        .gap(px(12.))
        .when(page == Captions, |v| v.child(dynamic(move || caption(s))))
        .when(page == Dictation, |v| {
            v.child(
                view()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .h(px(if inline { 100. } else { 205. }))
                    .child(
                        action("听写", move || toggle_dictation(s))
                            .w(px(54.))
                            .h(px(54.))
                            .bg(rgb(t.soft))
                            .rounded_full()
                            .child(icon(Dictation, t.accent, 24.)),
                    )
                    .child(dynamic(move || {
                        let active = s.busy.get().is_some_and(|v| v.0 == page);
                        let peaks = s.peaks.get();
                        view()
                            .flex_row()
                            .gap(px(3.))
                            .h(px(30.))
                            .items_center()
                            .children(peaks.into_iter().enumerate().map(|(i, peak)| {
                                let height = if active {
                                    3. + peak.sqrt().min(1.) * 26.
                                } else {
                                    4. + (i as f32 * 1.48).sin().abs()
                                        * 14.
                                        * (i as f32 * 0.1).sin().abs()
                                };
                                view()
                                    .w(px(3.))
                                    .h(px(height))
                                    .rounded_full()
                                    .bg(rgb(if active { t.accent } else { t.track }))
                            }))
                    })),
            )
        })
        .child(
            view()
                .flex_row()
                .justify_between()
                .flex_wrap()
                .items_center()
                .child(line(label, 13.5, t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(
                    view()
                        .flex_row()
                        .child(when(
                            move || {
                                let raw = document.original.get();
                                !raw.is_empty() && raw != doc.get() && s.busy.get().is_none()
                            },
                            move || {
                                button("还原", false, move || {
                                    doc.set(document.original.get_untracked())
                                })
                            },
                        ))
                        .child(when(
                            move || document.has_previous() && s.busy.get().is_none(),
                            move || {
                                button("换稿", false, move || document.swap())
                                    .tooltip(text("切换至上一份草稿"))
                            },
                        ))
                        .when(page == Dictation, |v| {
                            v.child(button("润色", false, move || {
                                s.transform(engine::Task::Polish, doc)
                            }))
                        })
                        .child(button("复制", false, move || s.copy(doc.get_untracked()))),
                ),
        )
        .child(
            editor(
                label,
                if page == Dictation {
                    "点击麦克风，或按 Ctrl + Shift + D"
                } else {
                    "结果会显示在这里"
                },
                if inline {
                    150.
                } else if page == Dictation {
                    190.
                } else {
                    300.
                },
                move || doc.get(),
                move |v| doc.set(v.into()),
            )
            .readonly(move || s.busy.get().is_some_and(|v| v.0 == page)),
        )
        .child(
            text(move || {
                if s.busy.get().is_some_and(|v| v.0 == page) {
                    s.partial.get()
                } else {
                    String::new()
                }
            })
            .text_color(rgb(t.accent))
            .text_size(px(15.)),
        )
}
