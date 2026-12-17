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
    let split = signal(420.);
    let previous = stored((s.layout.get_untracked(), s.page.get_untracked()));
    let short = computed(move || s.width.get() < 964.);
    view()
        .flex_1()
        .flex_col()
        .p_safe_area()
        .font_family(FONT)
        .on_layout(move |b: &Bounds<Points>| s.width.set(b.size.width.0))
        .child(dynamic(move || {
            let t = theme();
            let mode = s.layout.get();
            let page = s.page.get();
            let (last_mode, last_page) = previous.replace((mode, page));
            let slide = if last_mode != mode {
                if mode == Layout::Pro { 16. } else { -16. }
            } else if page == last_page {
                0.
            } else if (page as usize) > (last_page as usize) {
                12.
            } else {
                -12.
            };
            let body = workspace_body(s, page, mode, split);
            view()
                .flex_1()
                .flex_col()
                .bg(rgb(t.bg))
                .child(dynamic(move || toolbar(s, page, mode, short.get())))
                .child(notice(s))
                .child(if slide == 0. {
                    body
                } else {
                    entrance(body, slide)
                })
        }))
}

fn select_tab(s: Studio, tab: usize) {
    s.panel.set(false);
    s.tab.set(tab);
}
fn workspace_body(s: Studio, page: Page, mode: Layout, split: Signal<f32>) -> View {
    let t = theme();
    let compact = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    let work = matches!(page, Dictation | Captions | Transcript | Assistant);
    let dual = mode == Layout::Split && work;
    let directory = mode == Layout::Split && !work;
    let tab = computed(move || s.tab.get().min(tabs(page).len() - 1));
    let pad = if compact {
        18.
    } else if dual {
        PAD
    } else {
        32.
    };
    let prev = stored(tab.get_untracked());
    let available = signal(640.);
    let form = view()
        .w_full()
        .max_w(px(720.))
        .flex_col()
        .px(px(pad))
        .pt(px(if pro { 14. } else { 20. }))
        .pb(px(24.))
        .when(!pro && !directory, |v| {
            v.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mb(px(18.))
                    .child(heading(page.name()))
                    .when(compact && matches!(page, Lexicon | Models), |v| {
                        v.child(button("返回设置", false, move || s.go(Settings)))
                    }),
            )
        })
        .when(
            !pro && tabs(page).len() > 1 && !(directory && page == Settings),
            |v| {
                v.child(
                    segments(tabs(page), move || tab.get(), move |i| select_tab(s, i)).mb(px(16.)),
                )
            },
        )
        .child(dynamic(move || {
            let selected = tab.get();
            let last = prev.replace(selected);
            let content = controls(s, page, selected);
            if last == selected {
                content
            } else {
                entrance(content, if selected > last { 10. } else { -10. })
            }
        }))
        .when(compact && work, |v| {
            v.child(when(
                move || s.busy.get().is_none(),
                move || {
                    view()
                        .mt(px(18.))
                        .child(dynamic(move || primary(s, page, tab.get())))
                },
            ))
        })
        .when(work && !dual, |v| {
            v.child(view().mt(px(22.)).child(stage(s, page, true)))
        });
    let inspector = view()
        .flex_col()
        .min_w(px(0.))
        .when(dual, |v| {
            v.flex_none()
                .w(move || Length::from(px(clamp_width(split.get(), s.width.get()))))
        })
        .when(!dual, |v| v.flex_1())
        .when(pro || directory, |v| {
            v.child(
                view()
                    .h(px(62.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .justify_center()
                    .child(
                        view()
                            .w_full()
                            .max_w(px(720.))
                            .px(px(pad))
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(dynamic(move || {
                                heading(if directory && page != Settings {
                                    page.name()
                                } else {
                                    tabs(page)[tab.get()]
                                })
                            }))
                            .when(work, |v| {
                                v.child(dynamic(move || primary(s, page, tab.get())))
                            }),
                    ),
            )
        })
        .child(scroll().flex_1().min_h(px(0.)).child(form))
        .when(dual, |v| {
            v.child(
                view()
                    .flex_none()
                    .px(px(PAD))
                    .pt(px(12.))
                    .pb(px(18.))
                    .child(dynamic(move || primary(s, page, tab.get()))),
            )
        });
    view()
        .flex_1()
        .flex_row()
        .min_h(px(0.))
        .overflow_hidden()
        .when(pro, |v| {
            v.child(rail(s, page)).child(if tabs(page).len() == 1 {
                settings_nav(s, page)
            } else {
                nodes(s, page)
            })
        })
        .when(directory, |v| v.child(settings_nav(s, page)))
        .child(inspector)
        .when(dual, |v| {
            v.child(divider(s, split)).child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .bg(rgb(t.stage))
                    .on_layout(move |b: &Bounds<Points>| available.set(b.size.height.0))
                    .child(
                        scroll().flex_1().child(
                            view()
                                .min_h(move || Length::from(px(available.get().max(490.))))
                                .p(px(28.))
                                .child(stage(s, page, false)),
                        ),
                    ),
            )
        })
}

fn clamp_width(left: f32, width: f32) -> f32 {
    left.round().clamp(340., (width - 381.).max(340.))
}

fn divider(s: Studio, split: Signal<f32>) -> View {
    let t = theme();
    let origin = stored(0.);
    let set = move |n| split.set(clamp_width(n, s.width.get_untracked()));
    view()
        .flex_none()
        .w(px(9.))
        .mx(px(-4.))
        .z_index(1)
        .pointer_events(nsh_core::PointerEvents::BoxOnly)
        .items_center()
        .cursor(Cursor::ColResize)
        .focusable(true)
        .label("调整左右栏宽度")
        .tooltip(line("拖动调宽，双击恢复默认", 12., t.fg))
        .claim_touches(TouchClaim::on_move())
        .on_responder_grant(move |_: &ResponderEvent| {
            origin.replace(clamp_width(split.get_untracked(), s.width.get_untracked()));
        })
        .on_responder_move(move |e: &ResponderEvent| set(origin.get() + e.gesture.delta.x.0))
        .on_press(move |e: &PressEvent| {
            if e.clicks == 2 {
                split.set(420.)
            }
        })
        .on_key_down(move |e: &KeyEvent| {
            let current = clamp_width(split.get_untracked(), s.width.get_untracked());
            let step = if e.modifiers.shift { 48. } else { 16. };
            match e.key.as_ref() {
                "ArrowLeft" => set(current - step),
                "ArrowRight" => set(current + step),
                "Home" => set(340.),
                "End" => set(s.width.get_untracked()),
                _ => {}
            }
        })
        .child(view().flex_1().w(px(1.)).bg(rgb(t.line)))
        .hover(move |v| v.bg(rgb(t.soft)))
        .focus_visible(move |v| v.bg(rgb(t.soft)))
}

fn elapsed(s: Studio) -> Text {
    let t = theme();
    text(move || {
        let secs = s.elapsed.get() / 1000;
        format!("{:02}:{:02}", secs / 60, secs % 60)
    })
    .font_family(FONT)
    .text_size(px(12.))
    .text_color(rgb(t.muted))
}

fn notice(s: Studio) -> AnyElement {
    dynamic(move || {
        let t = theme();
        let message = s.message.get();
        let active = s
            .busy
            .get()
            .filter(|(p, _)| *p != s.page.get() || s.layout.get() == Layout::Single);
        view()
            .flex_none()
            .flex_col()
            .when(!message.is_empty(), |v| {
                v.child(
                    view()
                        .flex_row()
                        .items_center()
                        .px(px(16.))
                        .py(px(6.))
                        .gap(px(8.))
                        .child(
                            scroll()
                                .flex_1()
                                .max_h(px(84.))
                                .child(line(message, 13., RED)),
                        )
                        .child(tool("关闭", CLOSE, move || s.message.set(String::new()))),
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
                        .child(
                            action(page.name(), move || s.go(page))
                                .px(px(4.))
                                .tooltip(line(page.name(), 12., t.fg))
                                .child(icon(page, t.accent, 16.)),
                        )
                        .child(
                            text(move || s.status.get())
                                .font_family(FONT)
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(t.fg)),
                        )
                        .when(kind != Activity::Processing, |v| v.child(elapsed(s)))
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
        .hover(move |v| v.bg(rgb(if active { t.soft } else { t.well })))
        .border_1()
        .px(px(if small || vertical { 5. } else { 10. }))
        .gap(px(if vertical { 3. } else { 5. }))
        .when(vertical, |v| v.flex_col().w(px(48.)).h(px(46.)))
        .bg(rgb(if active { t.soft } else { t.bg }))
        .border_color(rgb(if active { t.soft_border } else { t.bg }))
        .when(!small, |v| {
            v.child(icon(p, color, if vertical { 18. } else { 15. }))
        })
        .child(line(label, if vertical { 11. } else { 12.5 }, color))
}

fn toolbar(s: Studio, page: Page, mode: Layout, short: bool) -> View {
    let t = theme();
    let bar = desk::title_bar();
    let narrow = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    let compact = narrow || short;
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
                    .tooltip(line(
                        if cfg!(target_os = "macos") {
                            "历史记录 · ⌘ ⇧ H"
                        } else {
                            "历史记录 · Ctrl + Shift + H"
                        },
                        12.,
                        t.fg,
                    ))
                    .when(page == History, |v| {
                        v.bg(rgb(t.soft))
                            .border_1()
                            .border_color(rgb(t.soft_border))
                    })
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
                    .h(px(40.))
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
                            let name = if pro {
                                "简易模式"
                            } else if preferred {
                                "已选专业"
                            } else {
                                "专业模式"
                            };
                            let hint = if preferred && !pro {
                                "加宽至 800 后恢复专业模式"
                            } else if cfg!(target_os = "macos") {
                                "切换模式 · ⌘ ⇧ M"
                            } else {
                                "切换模式 · Ctrl + Shift + M"
                            };
                            action(name, move || s.prefs.update(|p| p.pro = !preferred))
                                .tooltip(line(hint, 12., t.fg))
                                .px(px(7.))
                                .child(glyph(
                                    if pro {
                                        "M3 4h18v16H3zM3 9h18"
                                    } else {
                                        "M3 4h18v16H3zM8 4v16M13 4v16"
                                    },
                                    t.muted,
                                    16.,
                                ))
                                .child(line(name, 12., t.muted))
                        }))
                    }),
            )
        })
        .when(narrow, |v| v.child(navigation().h(px(40.))))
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

fn node(label: &str, active: bool, graphic: impl IntoElement, go: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, go)
        .justify_start()
        .gap(px(10.))
        .h(px(36.))
        .mb(px(3.))
        .border_1()
        .border_color(rgb(if active { t.soft_border } else { t.bg }))
        .bg(rgb(if active { t.soft } else { t.bg }))
        .hover(move |v| v.bg(rgb(if active { t.soft } else { t.well })))
        .child(graphic)
        .child(line(label, 13., if active { t.accent } else { t.fg }))
}
fn catalog(title: &str) -> View {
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
                .child(line(title, 14.5, t.fg).font_weight(FontWeight::SEMIBOLD)),
        )
}
fn nodes(s: Studio, page: Page) -> View {
    let t = theme();
    catalog(page.name()).children(tabs(page).iter().enumerate().map(|(i, &name)| {
        dynamic(move || {
            let active = s.tab.get() == i;
            let color = if active { t.accent } else { t.muted };
            let art = match (page, i) {
                (Dictation, 2) => glyph(ORB, color, 16.).into_element(),
                (Dictation, 1) | (Assistant, 0) => icon(Assistant, color, 16.).into_element(),
                (Assistant, 1) | (Lexicon, 0) | (Captions, 2) => {
                    icon(Lexicon, color, 16.).into_element()
                }
                (Assistant, 2) => icon(Transcript, color, 16.).into_element(),
                (Transcript, 1) | (Settings, 1) => icon(Dictation, color, 16.).into_element(),
                (Captions, 1) | (Lexicon, 1) => icon(Settings, color, 16.).into_element(),
                (Settings, 2) => icon(Models, color, 16.).into_element(),
                _ => icon(page, color, 16.).into_element(),
            };
            node(name, active, art, move || select_tab(s, i))
        })
    }))
}
fn settings_nav(s: Studio, page: Page) -> View {
    let t = theme();
    catalog("设置").child(
        scroll().flex_1().child(
            view().flex_col().children(
                [
                    (Settings, 0, "基础", Settings),
                    (Settings, 1, "麦克风", Dictation),
                    (Models, 0, "本地模型", Models),
                    (Lexicon, 0, "个人词库", Lexicon),
                    (History, 0, "历史记录", History),
                    (Settings, 2, "关于", Assistant),
                ]
                .map(|(to, i, name, art)| {
                    dynamic(move || {
                        let active = page == to && (page != Settings || s.tab.get() == i);
                        node(
                            name,
                            active,
                            icon(art, if active { t.accent } else { t.muted }, 16.),
                            move || {
                                s.go(to);
                                select_tab(s, i)
                            },
                        )
                    })
                }),
            ),
        ),
    )
}

fn caption_size(s: Studio) -> f32 {
    [20., 25., 30.][s.prefs.with(|p| p.caption_size)]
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
        .child(line(phrase, caption_size(s), t.fg).font_weight(FontWeight::SEMIBOLD))
}

fn stage(s: Studio, page: Page, inline: bool) -> View {
    let t = theme();
    let document = s.document(page);
    let doc = document.text;
    let busy = move || s.busy.get().is_some_and(|v| v.0 == page);
    let label = match page {
        Assistant => "处理结果",
        Transcript => "转写结果",
        Captions => "字幕记录",
        _ => "试说区",
    };
    let header = view()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(32.))
        .child(line(label, 13.5, t.fg).font_weight(FontWeight::SEMIBOLD))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(2.))
                .child(when(
                    move || busy() && s.layout.get() != Layout::Single,
                    move || {
                        view()
                            .flex_row()
                            .gap(px(6.))
                            .items_center()
                            .mr(px(6.))
                            .child(view().rounded_full().w(px(6.)).h(px(6.)).bg(rgb(
                                if matches!(s.busy.get(), Some((_, Activity::Mic))) {
                                    RED
                                } else {
                                    t.accent
                                },
                            )))
                            .child(if matches!(s.busy.get(), Some((_, Activity::Processing))) {
                                text(move || s.status.get())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                            } else {
                                elapsed(s)
                            })
                    },
                ))
                .child(when(
                    move || {
                        document
                            .original
                            .with(|raw| !raw.is_empty() && doc.with(|v| raw != v))
                            && !busy()
                    },
                    move || {
                        tool("还原原文", UNDO, move || {
                            doc.set(document.original.get_untracked())
                        })
                    },
                ))
                .child(when(
                    move || document.has_previous() && !busy(),
                    move || tool("切换至上一份草稿", SWAP, move || document.swap()),
                ))
                .child(when(
                    move || page == Dictation && !busy(),
                    move || {
                        tool("润色", icon_path(Assistant), move || {
                            s.transform(engine::Task::Polish, doc)
                        })
                        .disabled(move || doc.with(|v| v.trim().is_empty()))
                    },
                ))
                .child(
                    copy_button(move || doc.get_untracked(), s.message)
                        .disabled(move || doc.with(String::is_empty)),
                ),
        );
    let hint = match page {
        Dictation if cfg!(target_os = "macos") => "按 ⌘ ⇧ D，试着说一句话…",
        Dictation => "按 Ctrl + Shift + D，试着说一句话…",
        Captions => "开始字幕后，识别到的文字会逐行显示",
        Transcript => "转写完成后，可以在这里校对和编辑",
        _ => "处理后的文本会显示在这里",
    };
    let box_height = if inline {
        148.
    } else if page == Dictation {
        156.
    } else if page == Captions {
        258.
    } else {
        316.
    };
    view()
        .flex_col()
        .when(!inline, |v| v.flex_1())
        .when(page == Dictation && !inline, |v| {
            v.child(
                view()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .min_h(px(250.))
                    .child(view().max_w(px(570.)).w_full().child(demo::scene(s))),
            )
        })
        .when(page == Captions, |v| {
            v.child(
                view()
                    .justify_center()
                    .min_h(px(145.))
                    .when(!inline, |v| v.flex_1())
                    .child(dynamic(move || {
                        if busy() {
                            caption(s)
                        } else {
                            demo::subtitles(s, caption_size(s))
                        }
                    })),
            )
        })
        .when(!inline && matches!(page, Transcript | Assistant), |v| {
            v.child(
                view()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .min_h(px(100.))
                    .child(demo::overview(s, page)),
            )
        })
        .child(
            view()
                .flex_col()
                .gap(px(8.))
                .mt(px(if inline { 0. } else { 20. }))
                .child(header)
                .child(when(
                    move || {
                        inline && page != Captions && busy() && s.partial.with(|v| !v.is_empty())
                    },
                    move || {
                        text(move || s.partial.get())
                            .font_family(FONT)
                            .text_size(px(14.))
                            .text_color(rgb(t.accent))
                    },
                ))
                .child(
                    editor(
                        label,
                        move || {
                            if busy() {
                                String::new()
                            } else {
                                hint.to_owned()
                            }
                        },
                        box_height,
                        move || doc.get(),
                        move |v| doc.set(v.into()),
                    )
                    .readonly(busy),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::clamp_width;
    #[test]
    fn split_reserves_both_panes_at_the_desktop_breakpoint() {
        assert_eq!(clamp_width(420., 720.), 340.);
        assert_eq!(clamp_width(780., 1060.), 679.);
        assert_eq!(clamp_width(215., 1060.), 340.);
    }
}
