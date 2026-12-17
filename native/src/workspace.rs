use super::*;
use Page::*;
use application::Export;
use panels::{controls, primary, tabs};

pub fn workspace(s: Studio) -> View {
    shortcuts::bind(s, false);
    effect(move || {
        if s.recording_key.get().is_some() {
            return;
        }
        on_key("mod+shift+m", move |_| s.prefs.update(|p| p.pro = !p.pro));
        on_key("mod+shift+h", move |_| show_history(s));
        for (key, page) in shortcuts::NAVIGATION {
            on_key(key, move |_| s.go(page))
        }
    });
    let split = signal(420.);
    let previous = stored((s.layout.get_untracked(), s.page.get_untracked()));
    let short = computed(move || s.width.get() < 820.);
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
            let body = if page == Assistant && mode != Layout::Pro && !s.more.get() {
                panels::more(s)
            } else {
                workspace_body(s, page, mode, split)
            };
            view()
                .flex_1()
                .flex_col()
                .bg(rgb(t.bg))
                .child(dynamic(move || toolbar(s, page, mode, short.get())))
                .child(notice(s))
                .child(dialog(s))
                .child(if slide == 0. {
                    body
                } else {
                    entrance(body, slide)
                })
        }))
}

fn select_tab(s: Studio, tab: usize) {
    if s.busy.get_untracked().is_none() {
        s.trying.set(false)
    }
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
    let pad = if directory {
        36.
    } else if compact {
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
        .when(!dual, |v| v.max_w(px(if directory { 632. } else { 740. })))
        .flex_col()
        .px(px(pad))
        .pt(px(if pro {
            14.
        } else if directory {
            24.
        } else {
            20.
        }))
        .pb(px(24.))
        .when(directory, |v| {
            v.child(dynamic(move || {
                heading(if page == Settings {
                    ["通用与外观", "麦克风与提示音", "引导与关于"][tab.get()]
                } else if page == Models {
                    "模型与服务"
                } else {
                    page.name()
                })
            }))
        })
        .when(compact && !work, |v| {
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
            !pro && page != Assistant && tabs(page).len() > 1 && !(directory && page == Settings),
            |v| {
                v.child(
                    segmented(
                        tabs(page),
                        &tab_icons(page),
                        move || tab.get(),
                        move |i| select_tab(s, i),
                    )
                    .mb(px(22.)),
                )
            },
        )
        .when(!pro && page == Assistant, |v| {
            v.child(
                view()
                    .mb(px(22.))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        action("更多功能", move || s.more.set(false))
                            .px(px(6.))
                            .ml(px(-6.))
                            .child(glyph("m15 6-6 6 6 6", t.muted, 16.))
                            .child(line("更多功能", 12.5, t.muted)),
                    )
                    .child(dynamic(move || {
                        line(tabs(page)[tab.get()], 13., t.fg).font_weight(FontWeight::SEMIBOLD)
                    })),
            )
        })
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
        .when(pro, |v| {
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
                            .max_w(px(740.))
                            .px(px(pad))
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(dynamic(move || heading(tabs(page)[tab.get()])))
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
                    .pt(px(14.))
                    .pb(px(18.))
                    .child(dynamic(move || {
                        if page == Dictation && s.busy.get().is_none() {
                            panels::readiness(s).into_element()
                        } else {
                            primary(s, page, tab.get())
                        }
                    })),
            )
        });
    view()
        .flex_1()
        .flex_row()
        .min_h(px(0.))
        .overflow_hidden()
        .when(pro, |v| v.child(rail(s, page)).child(nodes(s, page)))
        .when(directory, |v| v.child(settings_nav(s, page)))
        .child(inspector)
        .when(dual, |v| {
            v.child(divider(s, split)).child(if page == Dictation {
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .bg(rgb(t.stage))
                    .px(px(32.))
                    .py(px(28.))
                    .justify_center()
                    .items_center()
                    .child(view().w_full().max_w(px(620.)).child(demo::scene(s)))
            } else {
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
                    )
            })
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

fn show_history(s: Studio) {
    if s.layout.get_untracked() == Layout::Pro {
        s.go(History)
    } else {
        s.modal.set(Some((History, 0)))
    }
}
fn tab_icons(page: Page) -> Vec<&'static str> {
    match page {
        Dictation => vec![icon_path(Dictation), icon_path(Assistant), ORB],
        Transcript => vec![icon_path(Transcript), icon_path(Dictation)],
        Captions => vec![icon_path(Captions), icon_path(Settings), icon_path(Lexicon)],
        _ => vec![],
    }
}

fn nav(s: Studio, p: Page, label: &str, active: bool, vertical: bool, small: bool) -> View {
    let t = theme();
    let color = if active { t.accent } else { t.muted };
    action(p.name(), move || s.go(p))
        .hover(move |v| v.bg(rgb(if active { t.soft } else { t.well })))
        .border_1()
        .px(px(if small || vertical { 5. } else { 12. }))
        .gap(px(if vertical { 2. } else { 6. }))
        .h(px(28.))
        .when(vertical, |v| v.flex_col().w(px(48.)).h(px(46.)))
        .bg(rgb(if active { t.soft } else { t.bg }))
        .border_color(rgb(if active { t.soft_border } else { t.bg }))
        .when(!small, |v| {
            v.child(glyph(
                if p == Assistant && !vertical {
                    GRID
                } else {
                    icon_path(p)
                },
                color,
                if vertical { 17. } else { 13.5 },
            ))
        })
        .child(
            line(label, if vertical { 11. } else { 12.5 }, color).when(active, |v| {
                v.font_weight(if vertical {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
            }),
        )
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
            .gap(px(4.))
            .items_center()
            .justify_center()
            .children(
                [
                    (Dictation, "语音输入", "听写"),
                    (Captions, "字幕工具", "字幕"),
                    (Transcript, "录音转写", "转写"),
                    (Assistant, "更多功能", "更多"),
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
    };
    let history = || {
        action("听写历史", move || show_history(s))
            .tooltip(line("听写历史", 12., t.fg))
            .w(px(26.))
            .h(px(26.))
            .px(px(0.))
            .child(icon(History, t.muted, 15.))
    };
    view()
        .flex_col()
        .flex_none()
        .border_b_1()
        .border_color(rgb(t.line))
        .when(is_desktop(), |v| {
            v.child(
                view()
                    .h(px(41.))
                    .pl(px(bar.left.0 + 16.))
                    .pr(px(right + 6.))
                    .flex_row()
                    .items_center()
                    .window_drag(true)
                    .when(cfg!(windows), |v| {
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .min_w(px(104.))
                                .child(icon(Dictation, t.accent, 18.))
                                .child(line("说吧!", 13., t.fg).font_weight(FontWeight::SEMIBOLD))
                                .child(line("测试版", 11., t.subtle)),
                        )
                    })
                    .child(view().flex_1())
                    .when(!pro && !narrow, |v| v.child(navigation()))
                    .child(view().flex_1())
                    .when(!pro, |v| v.child(history())),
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
                            (Dictation, "输入"),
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
        .h(px(34.))
        .mb(px(2.))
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
    view()
        .w(px(196.))
        .flex_none()
        .border_r_1()
        .border_color(rgb(t.line))
        .px(px(12.))
        .py(px(16.))
        .child(
            scroll().flex_1().child(
                view().flex_col().children(
                    [
                        (Settings, 0, "通用与外观", GRID),
                        (Models, 0, "模型与服务", icon_path(Models)),
                        (Settings, 1, "麦克风与提示音", VOLUME),
                        (Settings, 2, "引导与关于", INFO),
                    ]
                    .map(|(to, i, name, art)| {
                        dynamic(move || {
                            let active = page == to && (page != Settings || s.tab.get() == i);
                            node(
                                name,
                                active,
                                glyph(art, if active { t.accent } else { t.muted }, 16.),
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

pub fn caption(s: Studio) -> View {
    let t = theme();
    let height = desk::window_state()
        .and_then(|w| w.display)
        .and_then(desk::display)
        .map_or(1080., |d| d.bounds.size.height.0);
    let phrase = if s.busy.get() == Some((Captions, Activity::Mic)) {
        s.live_caption
    } else {
        demo::subtitle_sample(s)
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
            text(move || phrase.get())
                .font_family(FONT)
                .text_size(px(demo::caption_font(s, height)))
                .text_color(rgb(t.fg))
                .font_weight(FontWeight::SEMIBOLD)
                .text_center(),
        )
}

fn empty_media(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    let edit = page == Captions && tab == 2;
    let hint = match (page, tab) {
        (Captions, 2) => "导入已有 SRT / VTT 字幕直接精修",
        (Captions, _) => "选择音视频后即可生成带时间轴的 SRT / VTT 字幕",
        _ => "上传会议/电话录音或开始实时录制，转写完成后可生成 AI 纪要",
    };
    view()
        .flex_1()
        .min_h(px(160.))
        .items_center()
        .justify_center()
        .gap(px(if edit { 12. } else { 10. }))
        .child(if edit {
            glyph("M14 2H5v20h14V7l-5-5v5h5M8 12h8M8 16h8", t.faint, 24.).into_element()
        } else {
            icon(page, t.faint, 24.).into_element()
        })
        .child(line(hint, 13., if edit { t.muted } else { t.subtle }).text_center())
        .when(edit, |v| {
            v.child(button("导入字幕文件", true, move || {
                s.import_captions()
            }))
        })
}

fn stage(s: Studio, page: Page, inline: bool) -> View {
    if !matches!(page, Transcript | Captions) {
        return document_editor(s, page, inline);
    }
    let doc = s.document(page);
    let empty = computed(move || {
        doc.text.with(String::is_empty)
            && doc.original.with(String::is_empty)
            && !doc.has_previous()
            && !s.busy.get().is_some_and(|v| v.0 == page)
    });
    view().flex_1().child(dynamic(move || {
        let tab = s.tab.get();
        let live = page == Captions && tab == 1;
        if empty.get() && !live {
            return empty_media(s, page, tab);
        }
        view()
            .flex_col()
            .flex_1()
            .when(live, |v| {
                v.child(
                    view()
                        .flex_1()
                        .min_h(px(145.))
                        .justify_center()
                        .child(dynamic(move || demo::subtitles(s))),
                )
            })
            .when(!empty.get() && (!live || inline), |v| {
                v.child(document_editor(s, page, inline))
            })
    }))
}

fn document_editor(s: Studio, page: Page, inline: bool) -> View {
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
        .flex_wrap()
        .min_h(px(32.))
        .child(line(label, 13.5, t.fg).font_weight(FontWeight::SEMIBOLD))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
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
                .when(matches!(page, Transcript | Captions), |v| {
                    v.when(page == Transcript, |v| {
                        v.child(
                            tool("生成 AI 纪要", icon_path(Assistant), move || {
                                s.transform(engine::Task::Summary, doc)
                            })
                            .disabled(move || busy() || doc.with(String::is_empty)),
                        )
                    })
                    .child(
                        tool(
                            "导出纯文本",
                            "M12 15V3m-5 5 5-5 5 5M4 15v5h16v-5",
                            move || s.export(page, Export::Text),
                        )
                        .disabled(move || busy() || doc.with(String::is_empty)),
                    )
                    .child(
                        button("SRT", false, move || s.export(page, Export::Srt))
                            .disabled(move || busy() || doc.with(String::is_empty))
                            .tooltip(line("导出字幕，识别时间按分段估算", 12., t.fg)),
                    )
                    .child(
                        button("VTT", false, move || s.export(page, Export::Vtt))
                            .disabled(move || busy() || doc.with(String::is_empty)),
                    )
                })
                .child(
                    copy_button(move || doc.get_untracked(), s.message)
                        .disabled(move || doc.with(String::is_empty)),
                ),
        );
    let hint = match page {
        Dictation => "试着说一句话…",
        Captions => "开始字幕后，识别到的文字会逐行显示",
        Transcript => "转写完成后，可以在这里校对和编辑",
        _ => "处理后的文本会显示在这里",
    };
    let box_height = if inline {
        148.
    } else if page == Captions {
        258.
    } else {
        316.
    };
    view()
        .flex_col()
        .when(!inline, |v| v.flex_1())
        .when(!inline && page == Assistant, |v| {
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
                        (inline || page == Transcript)
                            && page != Captions
                            && busy()
                            && s.partial.with(|v| !v.is_empty())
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
                                if page == Dictation {
                                    format!("{}，{hint}", shortcuts::prompt(s))
                                } else {
                                    hint.to_owned()
                                }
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

fn dialog(s: Studio) -> AnyElement {
    let shown = signal(s.modal.get_untracked());
    effect(move || {
        if let Some(target) = s.modal.get() {
            shown.set(Some(target))
        } else if shown.get_untracked().is_some() {
            let ms = duration(140.);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if s.modal.get_untracked().is_none() {
                    shown.set(None)
                }
            });
        }
    });
    dynamic(move || {
        let Some((page, tab)) = shown.get() else {
            return view().h(px(0.)).into_element();
        };
        let t = theme();
        let close = move || s.modal.set(None);
        let title = match (page, tab) {
            (History, _) => "听写历史",
            (Lexicon, 0) => "个性设定",
            _ => "本地规则",
        };
        let phase = animated_value(if s.preview { 1. } else { 0. });
        effect(move || {
            if s.modal.get().is_some() {
                let _ = phase.timing(1., duration(180.), Easing::Bezier(0.22, 1., 0.36, 1.));
            } else {
                let _ = phase.timing(0., duration(140.), Easing::Bezier(0.42, 0., 1., 1.));
            }
        });
        overlay()
            .absolute()
            .inset(px(0.))
            .on_cancel(close)
            .closing(move || s.modal.get().is_none())
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&phase)
                    .on_press(close),
            )
            .child(
                view()
                    .w_full()
                    .max_w(px(if page == History { 920. } else { 768. }))
                    .h(relative(0.8))
                    .max_h(px(720.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(rgb(t.overlay))
                    .shadow(menu_shadow())
                    .bind_opacity(&phase)
                    .bind_scale(&phase.mul(0.025).add(0.975))
                    .bind_translate_y(&phase.mul(-8.).add(8.))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(20.))
                            .py(px(14.))
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(line(title, 15., t.fg).font_weight(FontWeight::SEMIBOLD))
                            .child(tool("关闭", CLOSE, close)),
                    )
                    .child(
                        scroll()
                            .flex_1()
                            .child(view().p(px(20.)).child(controls(s, page, tab))),
                    ),
            )
            .into_element()
    })
}
