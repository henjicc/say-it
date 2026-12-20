use super::*;
use Page::*;
use application::Export;
use panels::{controls, primary, tabs};

fn navigation_motion(
    (last_mode, last_page, _): (Layout, Page, bool),
    (mode, page, detail): (Layout, Page, bool),
) -> SlideMotion {
    let rank = |p| {
        [
            Dictation, Assistant, Captions, Transcript, Models, Lexicon, Developer, History,
            Settings,
        ]
        .iter()
        .position(|&v| v == p)
        .unwrap_or_default()
    };

    if last_mode != mode {
        SlideMotion::Horizontal(mode == Layout::Pro)
    } else if page == last_page {
        SlideMotion::Horizontal(detail)
    } else if mode == Layout::Pro {
        SlideMotion::Vertical(rank(page) > rank(last_page))
    } else {
        SlideMotion::Main((page as usize) > (last_page as usize))
    }
}

pub fn workspace(s: Studio) -> View {
    shortcuts::bind(s, false);
    about::observe_environment(s);
    effect(move || {
        if s.recording_key.get().is_some() || s.modal.get().is_some() {
            return;
        }
        on_key("mod+shift+m", move |_| s.prefs.update(|p| p.pro = !p.pro));
        on_key("mod+shift+h", move |_| show_history(s));
        for (key, page) in shortcuts::NAVIGATION {
            on_key(key, move |_| s.go(page))
        }
    });
    let palette = computed(move || s.prefs.with(|p| p.colors));
    let locale = computed(move || crate::i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone())));
    let split = signal(
        s.prefs
            .with_untracked(|p| p.split_width.unwrap_or(420) as f32),
    );
    let short = computed(move || s.width.get() < 820.);
    view()
        .flex_1()
        .flex_col()
        .p_safe_area()
        .font_family(FONT)
        .on_layout(move |b: &Bounds<Points>| s.width.set(b.size.width.0))
        .child(dynamic(move || {
            crate::i18n::set_active(locale.get());
            nsh_core::element::provide_context(Theme::resolve(palette.get(), dark()));
            let t = theme();
            view()
                .flex_1()
                .flex_col()
                .bg(rgb(t.bg))
                .child(dynamic(move || {
                    toolbar(s, s.page.get(), s.layout.get(), short.get())
                }))
                .child(notice(s))
                .child(dialog(s))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .flex_row()
                        .child(when(
                            move || s.layout.get() == Layout::Pro,
                            move || dynamic(move || rail(s, s.page.get())),
                        ))
                        .child(cross_slide(
                            true,
                            move || {
                                let mode = s.layout.get();
                                let page = s.page.get();
                                (
                                    mode,
                                    page,
                                    page == Assistant && mode != Layout::Pro && s.more.get(),
                                )
                            },
                            navigation_motion,
                            move |(mode, page, detail)| {
                                let body = if page == Assistant && mode != Layout::Pro && !detail {
                                    panels::more(s)
                                } else {
                                    workspace_body(s, page, mode, split)
                                };
                                body.bg(rgb(t.bg))
                            },
                        )),
                )
        }))
}

fn select_tab(s: Studio, tab: usize) {
    if s.page.get_untracked() == Captions && !s.finish_caption() {
        return;
    }
    if s.busy.get_untracked().is_none() {
        s.trying.set(false)
    }
    s.tab.set(tab);
}
fn workspace_body(s: Studio, page: Page, mode: Layout, split: Signal<f32>) -> View {
    let target = search::Target::new();
    #[cfg(windows)]
    if s.preview
        && let Some(
            kind @ ("lab" | "tuning" | "templates" | "trial" | "injection" | "track" | "cuewave"
            | "cueedit" | "cueinsert" | "presets"),
        ) = std::env::args().nth(11).as_deref()
        && (mode == Layout::Pro || !matches!(kind, "track" | "cuewave" | "cueedit" | "cueinsert" | "presets"))
    {
        let y = if !matches!(kind, "tuning" | "templates") {
            2000.
        } else {
            415.
        };
        spawn(async move {
            timer(std::time::Duration::from_millis(200)).await;
            target.scroll.scroll_to(point(px(0.), px(y)), false);
        });
    }
    let t = theme();
    let compact = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    let work = matches!(page, Dictation | Captions | Transcript | Assistant);
    let dual = mode == Layout::Split && work;
    let directory = mode == Layout::Split && !work;
    let model_directory = directory && page == Models;
    let last_tab = stored(s.tab.get_untracked());
    let tab = computed(move || {
        if s.page.get() == page && s.layout.get() == mode {
            let selected = s.tab.get();
            last_tab.replace(if !pro && selected >= tabs(page).len() {
                0
            } else {
                selected
            });
        }
        last_tab.get()
    });
    if pro || directory {
        effect(move || {
            let _ = tab.get();
            target.scroll.scroll_to(point(px(0.), px(0.)), false);
        });
    }
    let pad = if directory {
        36.
    } else if compact {
        18.
    } else if page == History {
        32.
    } else if dual {
        PAD
    } else {
        40.
    };

    let available = signal(640f32);
    let form = view()
        .w_full()
        .when(!dual, |v| {
            v.max_w(px(if matches!(page, History | Developer) {
                920. + 2. * pad
            } else if directory {
                632.
            } else {
                820.
            }))
        })
        .flex_col()
        .px(px(pad))
        .pt(px(if pro {
            20.
        } else if directory {
            24.
        } else {
            20.
        }))
        .pb(px(if pro { 40. } else { 24. }))
        .when(directory && !model_directory, |v| {
            v.child(dynamic(move || {
                heading(if page == Settings {
                    tabs(Settings)[tab.get()]
                } else {
                    page.name()
                })
            }))
        })
        .when(model_directory, |v| {
            v.child(dynamic(move || heading(panels::title(Models, tab.get(), false))))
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
            !pro
                && page != Assistant
                && tabs(page).len() > 1
                && !(directory && matches!(page, Settings | Models)),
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
                        let id = tab.get();
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(glyph(
                                [
                                    panels::TRANSLATE,
                                    panels::EDIT,
                                    icon_path(Assistant),
                                    panels::AUDIO,
                                    icon_path(Assistant),
                                    icon_path(Transcript),
                                ][id],
                                t.accent,
                                14.,
                            ))
                            .child(
                                line(tabs(page)[id], 13., t.fg).font_weight(FontWeight::SEMIBOLD),
                            )
                    })),
            )
        })
        .child(cross_slide(
            false,
            move || tab.get(),
            move |last, selected| {
                let rank = |id| {
                    if pro {
                        panels::sections(page)
                            .iter()
                            .position(|v| v.0 == id)
                            .unwrap_or_default()
                    } else {
                        id
                    }
                };

                let next = rank(selected) > rank(last);
                if pro || directory {
                    SlideMotion::Vertical(next)
                } else {
                    SlideMotion::Horizontal(next)
                }
            },
            move |selected| {
                let content = if pro {
                    target.section(page, selected);
                    view()
                        .child(
                            view()
                                .flex_row()
                                .min_h(px(32.))
                                .items_center()
                                .mb(px(20.))
                                .child(search::mark(
                                    if page == Models && selected == crate::provider::CUSTOM_TAB {
                                        view().child(dynamic(move || {
                                            let current = s.active_custom_provider.get().and_then(|cid| {
                                                s.prefs.with(|p| {
                                                    p.custom_providers
                                                        .iter()
                                                        .find(|c| c.id == cid)
                                                        .cloned()
                                                })
                                            });
                                            let (icon_key, title_el) = match current {
                                                Some(cp) => (
                                                    cp.kind,
                                                    raw_line(cp.display_name, 18., theme().fg)
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                ),
                                                None => ("llm-custom".into(), heading("模型来源")),
                                            };
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(12.))
                                                .child(crate::provider::brand(&icon_key, 18.))
                                                .child(title_el)
                                        }))
                                    } else {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(12.))
                                            .when(page == Models, |v| {
                                                if let Some((id, _)) =
                                                    crate::provider::provider(selected)
                                                {
                                                    v.child(crate::provider::brand(id, 18.))
                                                } else {
                                                    v
                                                }
                                            })
                                            .child(heading(panels::title(page, selected, true)))
                                            .when(
                                                cfg!(windows) && page == Dictation && selected == 7,
                                                |v| {
                                                    #[cfg(windows)]
                                                    {
                                                        v.child(crate::ime_panel::beta_pill())
                                                    }
                                                    #[cfg(not(windows))]
                                                    {
                                                        v
                                                    }
                                                },
                                            )
                                    },
                                    panels::title(page, selected, true),
                                ))
                                .child(view().flex_1())
                                .gap(px(8.))
                                .when(page == Models && selected == crate::provider::CUSTOM_TAB, |v| {
                                    v.child(when(
                                        move || s.active_custom_provider.with(Option::is_some),
                                        move || {
                                            tool(
                                                "删除供应商",
                                                "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                                                move || {
                                                    if let Some(cid) =
                                                        s.active_custom_provider.get_untracked()
                                                    {
                                                        s.pending_remove_provider.set(Some(cid));
                                                        s.modal.set(Some(
                                                            crate::provider::REMOVE_DIALOG,
                                                        ));
                                                    }
                                                },
                                            )
                                        },
                                    ))
                                })
                                .when(page == Dictation && selected == 3, |v| {
                                    v.child(switch("本地规则",move||s.prefs.with(|p|p.rules),move||s.prefs.update(|p|p.rules=!p.rules)))
                                })
                                .when(page == Dictation && selected == 4, |v| {
                                    v.child(switch("启用快捷短语",move||s.prefs.with(|p|p.snippets_enabled),move||s.prefs.update(|p|p.snippets_enabled=!p.snippets_enabled)))
                                })
                                .when(page == Dictation && selected == 5, |v| {
                                    v.child(crate::profile_panel::header_actions(s))
                                })
                                .when(page == Dictation && selected == 1, |v| {
                                    v.child(panels::polish_switch(s))
                                })
                                .when(page == Developer && selected == 2, |v| {
                                    v.child(when(
                                        move || !s.tools.runs.with(Vec::is_empty),
                                        move || picker::dropdown(s, picker::Picker::Run),
                                    ))
                                })
                                .when(page == History, |v| {
                                    v.child(secondary("历史设置", move || {
                                        if s.try_go(Settings) {
                                            s.tab.set(4)
                                        }
                                    }))
                                })
                                .when(page == Models && selected == crate::plugins::TAB, |v| {
                                    v.child(crate::plugins::actions(s))
                                })
                                .when(page == Models && selected == 1, |v| {
                                    v.child(panels::model_actions(s))
                                })
                                .when(page == Lexicon && selected == 0, |v| {
                                    v.child(crate::lexicon_panel::header_right(s))
                                })
                                .when(work, |v| {
                                    v.child(dynamic(move || {
                                        let idle = s.busy.get().is_none();
                                        if page == Assistant && selected == 3 {
                                            return crate::interpret::header(s).into_element();
                                        }
                                        if page == Captions && matches!(selected, 0 | 7)
                                            || page == Assistant
                                                && selected < 3
                                                && idle
                                                && s.composing.get()
                                                && s.assistant.text.with(String::is_empty)
                                            || page == Transcript
                                                && selected == 1
                                                && !matches!(
                                                    s.busy.get(),
                                                    Some((
                                                        Transcript,
                                                        Activity::File | Activity::Processing
                                                    ))
                                                )
                                            || page == Dictation && idle
                                            || page == Transcript
                                                && selected == 0
                                                && idle
                                                && s.media(page).with(Option::is_none)
                                        {
                                            return view().into_element();
                                        }
                                        if page == Captions && matches!(selected, 1 | 3 | 4 | 5 | 6)
                                        {
                                            return view()
                                                .flex_row()
                                                .gap(px(8.))
                                                .child(when(
                                                    move || s.live.text.with(|v| !v.is_empty()),
                                                    move || {
                                                        crate::timeline::exports(s, true, false)
                                                    },
                                                ))
                                                .child(
                                                    button(
                                                        if s.floating.get() {
                                                            "关闭预览"
                                                        } else {
                                                            "预览"
                                                        },
                                                        false,
                                                        move || s.floating.update(|v| *v = !*v),
                                                    )
                                                    .border_1()
                                                    .border_color(rgb(theme().edge))
                                                    .bg(rgb(theme().surface))
                                                    .disabled(move || !idle),
                                                )
                                                .child(primary(s, page, selected))
                                                .into_element();
                                        }
                                        primary(s, page, selected)
                                    }))
                                }),
                        )
                        .when(page == Dictation && selected == 0, |v| {
                            v.child(dynamic(move || about::readiness(s)))
                                .child(group("触发"))
                                .child(demo::scene(s, move || selected))
                        })
                        .when(page == Dictation && matches!(selected, 1 | 2 | 6), |v| {
                            v.child(demo::scene(s, move || selected))
                        })
                        .when(page == Assistant && selected < 3, |v| {
                            v.child(demo::assistant(s, selected))
                        })
                        .child(controls(s, page, selected, pro))
                } else {
                    controls(s, page, selected, pro)
                };
                content.bg(rgb(t.bg))
            },
        ))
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
            v.child(dynamic(move || {
                let id = tab.get();
                if pro
                    && (page == Dictation
                        || page == Transcript && (id == 1 || id == 2)
                        || page == Assistant && id == 3
                        || page == Captions && matches!(id, 1 | 3 | 4 | 5 | 6))
                {
                    return view();
                }
                view().mt(px(22.)).child(stage(s, page, true, id))
            }))
        });
    let inspector = view()
        .flex_col()
        .min_w(px(0.))
        .when(dual, |v| {
            v.flex_none()
                .w(move || Length::from(px(clamp_width(split.get(), s.width.get()))))
        })
        .when(!dual, |v| v.flex_1())
        .child(scroll_fade_at(
            target.scroll,
            target.offset,
            s.preview,
            view().w_full().when(pro, |v| v.items_center()).child(form),
        ))
        .when(dual, |v| {
            v.child(
                view()
                    .flex_none()
                    .px(px(PAD))
                    .pt(px(14.))
                    .pb(px(18.))
                    .child(dynamic(move || {
                        if page == Assistant
                            && tab.get() < 3
                            && !s.composing.get()
                            && s.busy.get().is_none()
                        {
                            view()
                                .flex_row()
                                .gap(px(8.))
                                .items_center()
                                .child(about::readiness(s).flex_1())
                                .child(panels::compose_button(s))
                                .into_element()
                        } else if page == Dictation && s.busy.get().is_none()
                            || page == Assistant && tab.get() == 3
                        {
                            about::readiness(s).into_element()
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
        .when(pro && page != History, |v| v.child(nodes(s, page, target)))
        .when(directory, |v| v.child(settings_nav(s, page)))
        .when(model_directory, |v| v.child(model_categories(s)))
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
                    .child(
                        view()
                            .w_full()
                            .max_w(px(620.))
                            .child(demo::scene(s, move || tab.get())),
                    )
            } else {
                let stage_panel = move |id| {
                    if page == Captions && id != 1 {
                        return view()
                            .flex_1()
                            .min_h(px(0.))
                            .bg(rgb(t.bg))
                            .child(stage(s, page, false, id))
                            .into_element();
                    }
                    scroll()
                        .flex_1()
                        .bg(rgb(if page == Transcript || page == Captions && id != 1 {
                            t.bg
                        } else {
                            t.stage
                        }))
                        .child(
                            view()
                                .min_h(move || Length::from(px(available.get().max(490.))))
                                .px(px(if page == Transcript { 0. } else { 32. }))
                                .py(px(if page == Transcript { 0. } else { 28. }))
                                .child(stage(s, page, false, id)),
                        )
                        .into_element()
                };
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .on_layout(move |b: &Bounds<Points>| available.set(b.size.height.0))
                    .child(if page == Captions {
                        cross_slide(
                            true,
                            move || tab.get(),
                            |old, new| SlideMotion::Horizontal(new > old),
                            move |id| view().flex_1().child(stage_panel(id)),
                        )
                        .into_element()
                    } else {
                        dynamic(move || stage_panel(tab.get()))
                    })
            })
        })
}

fn clamp_width(left: f32, width: f32) -> f32 {
    left.round().clamp(340., (width - 381.).max(340.))
}

fn divider(s: Studio, split: Signal<f32>) -> View {
    let t = theme();
    let origin = stored(0.);
    let dragging = signal(false);
    let save = move |width: f32| {
        split.set(width);
        s.prefs
            .update(|p| p.split_width = (width != 420.).then_some(width as u32));
    };
    let set = move |n| save(clamp_width(n, s.width.get_untracked()));
    let finish = move || {
        dragging.set(false);
        let width = split.get_untracked();
        if width != origin.get() {
            save(width)
        } else {
            split.set(
                s.prefs
                    .with_untracked(|p| p.split_width.unwrap_or(420) as f32),
            );
        }
    };
    view()
        .flex_none()
        .w(px(9.))
        .mx(px(-4.))
        .z_index(1)
        .pointer_events(nsh_core::PointerEvents::BoxOnly)
        .items_center()
        .cursor(Cursor::ColResize)
        .focusable(true)
        .label(crate::i18n::t("调整左右栏宽度").into_owned())
        .tooltip(line("拖动调宽，双击恢复默认", 12., t.fg))
        .claim_touches(TouchClaim::on_move())
        .on_responder_grant(move |_: &ResponderEvent| {
            dragging.set(true);
            let start = clamp_width(split.get_untracked(), s.width.get_untracked());
            split.set(start);
            origin.replace(start);
        })
        .on_responder_move(move |e: &ResponderEvent| {
            split.set(clamp_width(
                origin.get() + e.gesture.delta.x.0,
                s.width.get_untracked(),
            ))
        })
        .on_responder_release(move |_: &ResponderEvent| finish())
        .on_responder_terminate(move |_: &ResponderEvent| finish())
        .on_press(move |e: &PressEvent| {
            if e.clicks == 2 {
                save(420.)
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
        .child(
            view()
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .left(px(3.))
                .w(px(3.))
                .transition_colors()
                .duration(duration(FAST))
                .bg(move || -> AdaptiveColor {
                    if dragging.get() {
                        rgb(t.accent).into()
                    } else {
                        rgba(0).into()
                    }
                }),
        )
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
            .when(s.page.get() == Dictation, |v| {
                v.when_some(s.tools.collection(), |v, label| {
                    v.child(line(label, 12., t.muted).px(px(16.)).py(px(4.)))
                })
            })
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
                            text(move || crate::i18n::t(&s.status.get()).into_owned())
                                .font_family(FONT)
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(t.fg)),
                        )
                        .when(kind != Activity::Processing, |v| v.child(elapsed(s)))
                        .child(
                            button(
                                if kind == Activity::Mic {
                                    "结束"
                                } else {
                                    "取消"
                                },
                                false,
                                move || s.stop(),
                            )
                            .disabled(matches!(kind, Activity::Preparing | Activity::Saving)),
                        ),
                )
            })
    })
}

fn show_history(s: Studio) {
    if s.modal.get_untracked() == Some(crate::onboarding::DIALOG) {
        return;
    }
    if s.layout.get_untracked() == Layout::Pro {
        s.go(History)
    } else {
        s.modal.set(Some((History, 0)))
    }
}
fn tab_icons(page: Page) -> Vec<&'static str> {
    match page {
        Dictation => vec![icon_path(Dictation), icon_path(Assistant), ORB],
        Transcript => vec![panels::UPLOAD, icon_path(Dictation)],
        Captions => vec![
            icon_path(Assistant),
            "M8 8a6 6 0 0 0 0 8m8-8a6 6 0 0 1 0 8M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14M14 12a2 2 0 1 0-4 0 2 2 0 1 0 4 0",
            panels::EDIT,
        ],
        _ => vec![],
    }
}

fn nav(s: Studio, p: Page, label: &str, active: bool, vertical: bool, small: bool) -> View {
    let t = theme();
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    let color = if active { t.accent } else { t.muted };
    action(p.name(), move || s.go(p))
        .hover(move |v| v.bg(rgb(if active { t.soft } else { t.well })))
        .border_1()
        .px(px(if vertical { 2. } else if small { 5. } else { 12. }))
        .gap(px(if vertical { 2. } else { 6. }))
        .h(px(28.))
        .when(vertical, |v| {
            v.flex_col()
                .w(px(if en { 56. } else { 48. }))
                .h(px(46.))
        })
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
            line(
                label,
                if vertical {
                    if en { 10. } else { 11. }
                } else {
                    12.5
                },
                color,
            )
            .when(vertical, |v| v.max_w(relative(1.)).truncate())
            .when(active, |v| {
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
            .disabled(move || s.modal.get() == Some(crate::onboarding::DIALOG))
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
            .disabled(move || s.modal.get() == Some(crate::onboarding::DIALOG))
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
                                .child(app_mark())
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
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    let item = |(p, label)| nav(s, p, label, p == page, true, false);
    view()
        .flex_col()
        .flex_none()
        .w(px(if en { 66. } else { 60. }))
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
                    .children([(Models, "模型"), (Lexicon, "词库")].map(item))
                    .child(when(
                        move || s.developer.get(),
                        move || {
                            view()
                                .items_center()
                                .child(view().w(px(24.)).h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                                .child(nav(s, Developer, "开发者", page == Developer, true, false))
                        },
                    )),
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
        .gap(px(8.))
        .h(px(34.))
        .mb(px(2.))
        .border_1()
        .border_color(rgb(if active { t.soft_border } else { t.bg }))
        .bg(rgb(if active { t.soft } else { t.bg }))
        .hover(move |v| v.bg(rgb(if active { t.soft } else { t.well })))
        .child(graphic)
        .child(
            line(label, 13., if active { t.accent } else { t.fg })
                .min_w(px(0.))
                .truncate(),
        )
}
fn catalog(title: &str) -> View {
    let t = theme();
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    view()
        .w(px(if en { 232. } else { 216. }))
        .flex_none()
        .flex_col()
        .border_r_1()
        .border_color(rgb(t.line))
        .px(px(12.))
        .child(
            view()
                .h(px(60.))
                .pt(px(8.))
                .px(px(8.))
                .justify_center()
                .child(line(title, 14.5, t.fg).font_weight(FontWeight::SEMIBOLD)),
        )
}
fn nodes(s: Studio, page: Page, target: search::Target) -> View {
    let t = theme();
    catalog(match page {
        Captions => "字幕",
        Transcript => "转写",
        Lexicon => "词库",
        Assistant => "助手",
        _ => page.name(),
    })
    .when(page == Settings, |v| v.child(search::field(s, target)))
    .child(
        scroll()
            .flex_1()
            .child(
                view().children(
                    panels::sections(page)
                        .into_iter()
                        .map(move |(id, name, art)| {
                            dynamic(move || {
                                let active = s.tab.get() == id;
                                let source = if page == Models {
                                    crate::provider::provider(id)
                                } else {
                                    None
                                };
                                if let Some((key, _)) = source
                                    && id >= crate::provider::FIRST + 4
                                    && !active
                                    && !s.prefs.with(|p| p.asr_keys.contains(key))
                                {
                                    return view();
                                }
                                if page == Models
                                    && id == 2
                                    && !active
                                    && s.prefs.with(|p| {
                                        !p.services.iter().any(|svc| svc.provider_id.is_none())
                                    })
                                {
                                    return view();
                                }
                                let color = if active { t.accent } else { t.muted };
                                view()
                                    .when(
                                        page == Dictation
                                            && (id == 1 || id == 5 || (cfg!(windows) && id == 7))
                                            || page == Assistant && id == 3
                                            || page == Developer && id == 3,
                                        |v| v.child(view().h(px(1.)).my(px(8.)).bg(rgb(t.line))),
                                    )
                                    .when(page == Models && id == crate::plugins::TAB, |v| {
                                        let custom_list =
                                            s.prefs.with(|p| p.custom_providers.clone());
                                        let active_cid = s.active_custom_provider.get();
                                        let on_custom = s.tab.get() == crate::provider::CUSTOM_TAB;
                                        v.children(custom_list.into_iter().map(move |cp| {
                                            let is_active = on_custom
                                                && active_cid.as_deref() == Some(cp.id.as_str());
                                            let ready = s
                                                .prefs
                                                .with(|p| p.provider_llm_ready(&cp.id));
                                            let cid_go = cp.id.clone();
                                            node(
                                                &cp.display_name,
                                                is_active,
                                                crate::provider::brand(&cp.kind, 15.),
                                                move || {
                                                    s.active_custom_provider
                                                        .set(Some(cid_go.clone()));
                                                    select_tab(s, crate::provider::CUSTOM_TAB);
                                                },
                                            )
                                            .child(view().flex_1())
                                            .child(
                                                view()
                                                    .size(px(8.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgb(if ready {
                                                        t.success
                                                    } else {
                                                        t.faint
                                                    }))
                                                    .when(ready, |v| v.bg(rgb(t.success))),
                                            )
                                        }))
                                        .child(view().h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                                    })
                                    .when(page == Models && id == 1, |v| {
                                        v.child(
                                            view()
                                                .flex_row()
                                                .mt(px(8.))
                                                .px(px(10.))
                                                .items_center()
                                                .justify_between()
                                                .child(line("模型来源", 12., t.faint))
                                                .child(tool(
                                                    "添加大模型服务",
                                                    "M12 5v14M5 12h14",
                                                    move || s.modal.set(Some((Models, 0))),
                                                )),
                                        )
                                    })
                                    .when(page == Captions && matches!(id, 0 | 1), |v| {
                                        v.child(if id == 1 {
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .pt(px(14.))
                                                .mb(px(6.))
                                                .child(line("实时字幕", 12., t.faint))
                                                .child(dynamic(move || {
                                                    let running = s.busy.get()
                                                        == Some((Captions, Activity::Mic));
                                                    line(
                                                        if running {
                                                            "运行中"
                                                        } else {
                                                            "未运行"
                                                        },
                                                        12.,
                                                        if running { t.accent } else { t.faint },
                                                    )
                                                }))
                                        } else {
                                            group("生成字幕").mb(px(6.))
                                        })
                                    })
                                    .child(
                                        node(
                                            name,
                                            active,
                                            if let Some((key, _)) = source {
                                                crate::provider::brand(key, 15.)
                                            } else {
                                                view().child(glyph(art, color, 15.))
                                            },
                                            move || select_tab(s, id),
                                        )
                                        .when(
                                            page == Models
                                                && crate::provider::provider(id).is_some(),
                                            |v| {
                                                let (key, _) =
                                                    crate::provider::provider(id).unwrap();
                                                let ready = s.prefs.with(|p| {
                                                    p.asr_keys.contains(key)
                                                        || (key == "volcengine"
                                                            && p.asr_keys
                                                                .contains("volcengine:arkApiKey"))
                                                });
                                                v.child(view().flex_1()).child(
                                                    view()
                                                        .size(px(8.))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(if ready {
                                                            t.success
                                                        } else {
                                                            t.faint
                                                        }))
                                                        .when(ready, |v| v.bg(rgb(t.success))),
                                                )
                                            },
                                        )
                                        .when(cfg!(windows) && page == Dictation && id == 7, |v| {
                                            #[cfg(windows)]
                                            {
                                                v.child(crate::ime_panel::beta_pill())
                                            }
                                            #[cfg(not(windows))]
                                            {
                                                v
                                            }
                                        })
                                        .when_some(
                                            s.prefs.with(|p| {
                                                #[cfg(windows)]
                                                if (page, id) == (Dictation, 7)
                                                    && crate::ime_panel::ime_isolation_block_reason()
                                                        .is_some()
                                                {
                                                    return Some("已隔离".to_owned());
                                                }
                                                let off = match (page, id) {
                                                    (Dictation, 1) => !p.polish,
                                                    (Dictation, 3) => !p.rules,
                                                    (Dictation, 4) => !p.snippets_enabled,
                                                    (Dictation, 7) if cfg!(windows) => !p.ime.enabled,
                                                    (Captions, 3) => !p.style.translate,
                                                    (Captions, 4) => !p.subtitle_filter.enabled,
                                                    _ => false,
                                                };
                                                if off {
                                                    Some("已关闭".to_owned())
                                                } else if (page, id) == (Dictation, 4) {
                                                    let n = p.snippets.iter().filter(|v| v.enabled).count();
                                                    (n > 0).then(|| n.to_string())
                                                } else {
                                                    None
                                                }
                                            }),
                                            |v, badge| {
                                                v.child(view().flex_1()).child(
                                                    line(badge, 11., t.faint).flex_none(),
                                                )
                                            },
                                        ),
                                    )
                            })
                        }),
                ),
            ),
    )
    .when(page == Settings, |v| {
        v.child(
            action("关于", move || s.modal.set(Some((Settings, 0))))
                .justify_start()
                .h(px(34.))
                .mb(px(12.))
                .gap(px(10.))
                .child(glyph(INFO, t.subtle, 16.))
                .child(line("关于", 13., t.subtle)),
        )
    })
}

fn model_categories(s: Studio) -> View {
    let t = theme();
    catalog("模型与服务")
        .child(
            scroll().flex_1().child(
                view()
                    .child(dynamic(move || {
                        node(
                            "用途",
                            s.tab.get() == 0,
                            glyph(GRID, if s.tab.get() == 0 { t.accent } else { t.muted }, 15.),
                            move || select_tab(s, 0),
                        )
                    }))
                    .child(
                        view()
                            .flex_row()
                            .mt(px(10.))
                            .mb(px(4.))
                            .px(px(10.))
                            .child(line("模型来源", 12., t.faint)),
                    )
                    .child(dynamic(move || {
                        node(
                            "本地模型",
                            s.tab.get() == 1,
                            glyph(
                                "M3 4h18v6H3zM3 14h18v6H3zM6 7h1M6 17h1",
                                if s.tab.get() == 1 { t.accent } else { t.muted },
                                15.,
                            ),
                            move || select_tab(s, 1),
                        )
                    }))
                    .child(dynamic(move || {
                        node(
                            "供应商",
                            s.tab.get() == 2,
                            glyph(
                                icon_path(Models),
                                if s.tab.get() == 2 { t.accent } else { t.muted },
                                15.,
                            ),
                            move || select_tab(s, 2),
                        )
                    }))
                    .child(view().h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                    .child(dynamic(move || {
                        node(
                            "插件",
                            s.tab.get() == 3,
                            glyph(
                                crate::plugins::ICON,
                                if s.tab.get() == 3 { t.accent } else { t.muted },
                                15.,
                            ),
                            move || select_tab(s, 3),
                        )
                    })),
            ),
        )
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
                                    if s.try_go(to) {
                                        select_tab(s, i)
                                    }
                                },
                            )
                        })
                    }),
                ),
            ),
        )
}

pub fn caption(s: Studio) -> View {
    let display = computed(move || desk::window_state().and_then(|w| w.display));
    let style = computed(move || demo::caption_style(s));
    effect(move || {
        let Some(area) = display.get().and_then(desk::display).map(|d| d.bounds) else {
            return;
        };
        let frame = demo::CaptionFrame::new(&style.get(), area.size.width.0, area.size.height.0);
        desk::current_window().set_bounds(nsh_core::desktop::WindowFrame {
            x: Some(px(area.origin.x.0 + (area.size.width.0 - frame.width) / 2.)),
            y: Some(px(area.origin.y.0 + frame.top)),
            width: Some(px(frame.width)),
            height: Some(px(frame.height)),
            animated: Some(false),
        });
    });
    view().flex_1().window_drag(true).child(dynamic(move || {
        let monitor = display
            .get()
            .and_then(desk::display)
            .map(|d| d.bounds.size)
            .unwrap_or_else(|| nsh_core::geometry::size(px(1920.), px(1080.)));
        let frame = demo::CaptionFrame::new(&style.get(), monitor.width.0, monitor.height.0);
        let phrase = if s.busy.get() == Some((Captions, Activity::Mic)) || s.interpreting.sync.get()
        {
            [s.live_caption, s.translated]
        } else {
            demo::subtitle_sample(s)
        };
        frame.surface(s, phrase)
    }))
}

pub fn recorder(s: Studio) -> View {
    const WARN: u32 = 0xd9a441;
    const ERROR: u32 = 0xe5726c;
    const FG: u32 = 0xf1f5f9;
    let meter = move |track: usize, icon: &'static str| {
        let lost = computed(move || s.meters.with(|m| m[track].is_none()));
        view()
            .flex_row()
            .items_center()
            .gap(px(3.))
            .child(dynamic(move || {
                glyph(icon, if lost.get() { WARN } else { FG }, 14.)
            }))
            .child(
                view()
                    .w(px(16.))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .children((0..4).map(move |i| {
                        view()
                            .w(px(2.))
                            .rounded_full()
                            .bg(move || -> AdaptiveColor {
                                rgb(if lost.get() { WARN } else { FG }).into()
                            })
                            .h(move || {
                                Length::from(px(16.
                                    * s.meters.with(|m| m[track].unwrap_or_default()[i].max(0.12))))
                            })
                    })),
            )
    };
    let face = view()
        .w(px(208.))
        .h(px(36.))
        .flex_row()
        .items_center()
        .window_drag(true)
        .px(px(10.))
        .gap(px(8.))
        .rounded_full()
        .bg(rgb(0x181b22))
        .child(
            view()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .bg(move || -> AdaptiveColor {
                    rgb(
                        if s.meters
                            .with(|m| m[0].is_none() || cfg!(windows) && m[1].is_none())
                        {
                            WARN
                        } else {
                            ERROR
                        },
                    )
                    .into()
                }),
        )
        .child(
            text(move || application::short_clock(s.elapsed.get()))
                .font_family(FONT)
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(FG))
                .flex_1(),
        )
        .child(meter(0, icon_path(Dictation)))
        .when(cfg!(windows), |v| {
            v.child(meter(
                1,
                "M11 5L6 9H2v6h4l5 4V5M15.54 8.46a5 5 0 0 1 0 7.07",
            ))
        })
        .child(
            action("停止录制", move || {
                if s.busy.get_untracked() == Some((Transcript, Activity::Mic)) {
                    s.stop()
                }
            })
            .px(px(0.))
            .w(px(24.))
            .h(px(24.))
            .hover(|v| v.bg(rgba(0xffffff20)))
            .child(view().w(px(10.)).h(px(10.)).rounded(px(2.5)).bg(rgb(ERROR))),
        );
    slide(face, 0., false, 180.)
}

fn meeting_bar(s: Studio) -> View {
    let t = theme();
    let pulse = demo::timeline(s, 2000., 0.)
        .interpolate(&[0., 25., 50., 75., 100.], &[1., 0.75, 0.5, 0.75, 1.]);
    view()
        .flex_none()
        .flex_row()
        .items_center()
        .h(px(64.))
        .gap(px(10.))
        .px(px(20.))
        .border_t_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.stage))
        .child(
            view()
                .flex_none()
                .w(px(10.))
                .h(px(10.))
                .rounded_full()
                .bg(rgb(REC))
                .bind_opacity(&pulse),
        )
        .child(
            text(move || application::short_clock(s.elapsed.get()))
                .font_family("Consolas, monospace")
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.fg)),
        )
        .child(
            line(
                format!("正在录制（{}）", panels::MEETING_AUDIO),
                12.,
                t.subtle,
            )
            .flex_1()
            .min_w(px(0.))
            .truncate(),
        )
        .child(stop_button("停止并转写", 28., move || s.stop()))
}

fn empty_media(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    let edit = page == Captions && tab == 2;
    let recording = page == Transcript && s.busy.get() == Some((page, Activity::Mic));
    let hint = match (page, tab) {
        (Captions, 2) => "导入已有 SRT / VTT 字幕直接精修",
        (Captions, _) => "选择音视频后即可生成带时间轴的 SRT / VTT 字幕",
        _ if recording && cfg!(windows) => {
            "正在录制会议音频（麦克风 + 系统音频），停止后将自动转写并呈现对话稿"
        }
        _ if recording => "正在录制会议音频（麦克风），停止后将自动转写并呈现对话稿",
        _ => "上传会议/电话录音或开始实时录制，转写完成后可声文同步回听并生成 AI 纪要",
    };
    view()
        .flex_1()
        .min_h(px(160.))
        .when(page == Transcript, |v| v.px(px(32.)))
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
            v.child(
                line(
                    "支持改字、微调时间轴、拆分合并、整体偏移，可选挂载音视频边听边校",
                    12.,
                    t.subtle,
                )
                .text_center(),
            )
            .child(
                primary_face(action("导入字幕文件", move || s.import_captions()))
                    .gap(px(6.))
                    .h(px(28.))
                    .child(glyph(crate::script::IMPORT, on_accent(), 14.))
                    .child(line("导入字幕文件", 12.5, on_accent())),
            )
        })
}

fn stage(s: Studio, page: Page, inline: bool, tab: usize) -> View {
    if page == Assistant {
        let has = computed(move || {
            !s.document(page).text.with(String::is_empty)
                || s.busy.get().is_some_and(|(p, _)| p == Assistant)
        });
        return view().flex_1().justify_center().child(dynamic(move || {
            let id = tab;
            if id == 3 {
                return crate::interpret::stage(s, inline);
            }
            if !has.get() && id < 3 {
                return if inline && s.layout.get() == Layout::Pro {
                    view()
                } else {
                    demo::assistant(s, id)
                };
            }
            document_editor(s, page, inline)
        }));
    }
    if !matches!(page, Transcript | Captions) {
        return document_editor(s, page, inline);
    }
    let doc = if page == Captions {
        s.caption_document(tab)
    } else {
        s.document(page)
    };
    let empty = computed(move || {
        doc.text.with(String::is_empty)
            && doc.original.with(String::is_empty)
            && !doc.has_previous()
            && !doc.can_revert(false) && !doc.can_revert(true)
            && !s.busy.get().is_some_and(|v| v.0 == page)
    });
    view().flex_1().child(dynamic(move || {
        let live = page == Captions && tab == 1 && !inline;
        if page == Transcript
            && matches!(
                s.busy.get(),
                Some((Transcript, Activity::Preparing | Activity::Saving))
            )
        {
            return view().flex_1().items_center().justify_center().child(line(
                s.status.get(),
                13.,
                theme().subtle,
            ));
        }
        if page == Transcript && s.busy.get() == Some((page, Activity::Mic)) {
            return view()
                .flex_1()
                .flex_col()
                .child(empty_media(s, page, tab))
                .child(meeting_bar(s));
        }
        if s.busy.get() == Some((page, Activity::File))
            && (matches!(tab, 0 | 7) || page == Transcript)
        {
            return demo::weave(
                s,
                if page == Captions {
                    "正在生成字幕…"
                } else {
                    "正在转写录音…"
                },
            );
        }
        if page == Transcript
            && !empty.get()
            && !s
                .busy
                .get()
                .is_some_and(|(p, a)| p == page && a != Activity::Processing)
            && !doc.track().is_empty()
        {
            return transcript::dialogue(s, inline);
        }
        if page == Captions && s.busy.get() == Some((Captions, Activity::Processing)) {
            return view().flex_1().items_center().justify_center().child(
                text(move || crate::i18n::t(&s.status.get()).into_owned())
                    .text_size(px(13.))
                    .text_color(rgb(theme().muted)),
            );
        }
        if page == Captions && !empty.get() && matches!(tab, 0 | 2 | 7) && s.busy.get().is_none() {
            let editor = crate::timeline::workbench(s, doc, tab, inline);
            return if s.layout.get() == Layout::Pro {
                view()
                    .gap(px(8.))
                    .child(line("字幕", 12., theme().muted).font_weight(FontWeight::MEDIUM))
                    .child(editor)
            } else {
                editor
            };
        }
        if empty.get() && s.layout.get() == Layout::Pro && tab != 2 {
            return view();
        }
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
                                text(move || crate::i18n::t(&s.status.get()).into_owned())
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

pub fn dialog(s: Studio) -> AnyElement {
    let shown = signal(s.modal.get_untracked());
    effect(move || {
        if let Some(target) = s.modal.get() {
            shown.set(Some(target))
        } else if shown.get_untracked().is_some() {
            let ms = duration(140.);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if s.modal.try_get().flatten().is_none() {
                    shown.try_set(None);
                }
            });
        }
    });
    dynamic(move || {
        let Some((page, tab)) = shown.get() else {
            return view().h(px(0.)).into_element();
        };
        if (page, tab) == crate::onboarding::DIALOG {
            return crate::onboarding::show(s);
        }
        let t = theme();
        let close = move || {
            if s.resetting.get_untracked() {
                return;
            }
            s.clear_modal_state();
            s.modal.set(match (page, tab) {
                (Settings, 2) if s.layout.get_untracked() != Layout::Pro => Some((Settings, 3)),
                crate::history::SETTINGS_DIALOG => Some((History, 0)),
                _ => None,
            });
        };
        let about = page == Settings && tab == 0;
        let guide = (page, tab) == (Assistant, 3);
        let lang = signal(usize::from(
            guide && s.preview && std::env::args().nth(11).as_deref() == Some("interpreten"),
        ));
        let remove_plugin = (page, tab) == (Models, 3) && crate::plugins::removing(s);
        let model_import = (page, tab) == (Models, 3) && crate::plugins::importing_model(s);
        let confirm_plugin_action =
            (page, tab) == (Models, 3) && crate::plugins::confirming_action(s);
        let custom_provider_modal = (page, tab) == crate::provider::CUSTOM_DIALOG;
        let remove_provider_modal = (page, tab) == crate::provider::REMOVE_DIALOG;
        let llm_picker_modal = (page, tab) == crate::provider::LLM_PICKER_DIALOG;
        let position = (page, tab) == (Captions, 6);
        let script = (page, tab) == (Captions, 7);
        let persona = (page, tab) == (Lexicon, 0);
        let intent = (page, tab) == crate::intent_panel::DIALOG;
        let detailed = intent && s.layout.get_untracked() == Layout::Pro;
        let scenes = (page, tab) == crate::scenes::DIALOG;
        let templates = (page, tab) == crate::polish_panel::DIALOG;
        let notice = matches!(
            (page, tab),
            crate::context_panel::NOTICE | crate::context_panel::REDACTION
        );
        let vision_notice = (page, tab) == crate::template_panel::VISION_NOTICE;
        let acp_bypass = (page, tab) == crate::template_panel::ACP_BYPASS;
        let rename_speaker = (page, tab) == crate::transcript::RENAME_SPEAKER;
        let update_modal = (page, tab) == crate::settings_ext::UPDATE_DIALOG;
        let content_diag_modal = (page, tab) == crate::settings_ext::CONTENT_DIAG_DIALOG;
        let clear_logs_modal = (page, tab) == crate::settings_ext::CLEAR_LOGS_DIALOG;
        let reset_data_modal = (page, tab) == crate::settings_ext::RESET_DATA_DIALOG;
        let delete_profile_modal = (page, tab) == crate::profile_panel::DELETE_DIALOG;
        let title = match (page, tab) {
            (Settings, 1) => "环境状态",
            (Settings, 2) => "选择提示音",
            (Settings, 3) => "音频与提示音设置",
            crate::history::SETTINGS_DIALOG => "历史设置",
            crate::settings_ext::UPDATE_DIALOG => "检查更新",
            crate::settings_ext::CONTENT_DIAG_DIALOG => "开启临时正文日志",
            crate::settings_ext::CLEAR_LOGS_DIALOG => "确认清空诊断日志",
            crate::settings_ext::RESET_DATA_DIALOG => "确认重置全部数据",
            crate::profile_panel::DELETE_DIALOG => "确认删除听写方案",
            (Captions, 6) => "请在 OBS 中调整字幕位置",
            (Captions, 4) => "实时字幕词语过滤",
            (Captions, _) => "文稿对齐",
            (Lexicon, 3) => "快捷短语",
            (Models, 1) => "模型目录",
            (Models, 2) => "添加供应商",
            (Models, 3) if model_import => "安装本地模型",
            (Models, 3) if remove_plugin => "确认卸载插件",
            (Models, 3) if confirm_plugin_action => "确认执行插件操作",
            (Models, 3) => "安装 .sayit 包",
            crate::provider::CUSTOM_DIALOG => "供应商配置",
            crate::provider::REMOVE_DIALOG => "确认删除供应商",
            crate::provider::LLM_PICKER_DIALOG => "添加大模型",
            (Models, i) if i >= crate::provider::FIRST + engine::cloud::PROVIDERS.len() => {
                "添加识别模型"
            }
            (Models, i) if crate::provider::provider(i).is_some() => {
                crate::provider::provider(i).unwrap().1
            }
            (Models, _) => "添加大模型服务",
            crate::intent_panel::DIALOG => {
                if detailed {
                    "自动识别意图配置"
                } else {
                    "自动识别触发范围"
                }
            }
            crate::scenes::DIALOG => "软件场景名单",
            crate::polish_panel::DIALOG => "管理模板",
            crate::context_panel::NOTICE => {
                if s.layout.get_untracked() == Layout::Pro {
                    "开启软件上下文"
                } else {
                    "开启看屏识词"
                }
            }
            crate::context_panel::REDACTION => "关闭屏幕内容脱敏",
            (History, _) => "听写历史",
            (Assistant, 5) => {
                if s.pending_vision_switch.with_untracked(Option::is_some) {
                    "提问时将附带窗口截图"
                } else {
                    "开启提问时看屏截图"
                }
            }
            (Assistant, 6) => "确认开启完全放开（Bypass）？",
            (Assistant, 7) => "导出同声传译内容",
            (Assistant, 8) => "清空当前记录",
            (Assistant, 9) => "OBS 独立译音源",
            (Assistant, 3) => "同声传译使用指南",
            (Assistant, 0) => "翻译输入模板",
            (Assistant, 1) => "选区编辑模板",
            (Assistant, _) => "智能助手模板",
            (Transcript, 5) => "重命名说话人",
            (Lexicon, 0) => "个性设定",
            _ => "本地规则",
        };
        let still = s.preview;
        #[cfg(windows)]
        let still = still && crate::screenshot::frame().is_some();
        let start = if still || reduce_motion() { 1. } else { 0. };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let scale = animated_value(0.975 + 0.025 * start);
        let offset = animated_value((1. - start) * 8.);
        effect(move || {
            let open = s.modal.get().is_some();
            let (opacity, zoom, dy, ms, easing) = if open {
                (1., 1., 0., 180., Easing::Bezier(0.22, 1., 0.36, 1.))
            } else {
                (0., 0.985, 5., 140., Easing::Bezier(0.42, 0., 1., 1.))
            };
            let _ = scrim.timing(opacity, duration(if open { 160. } else { ms }), easing);
            let _ = phase.timing(opacity, duration(ms), easing);
            let _ = scale.timing(zoom, duration(ms), easing);
            let _ = offset.timing(dy, duration(ms), easing);
        });
        let close_button = element_ref();
        let pending_focus = stored(
            (intent || vision_notice || acp_bypass || (page == Assistant && tab >= 7)) && !s.preview,
        );
        overlay()
            .absolute()
            .inset(px(0.))
            .on_cancel(close)
            .closing(move || s.modal.get().is_none())
            .items_center()
            .justify_center()
            .p(px(if scenes || templates {0.}else{24.}))
            .when(about, |v| v.pt(px(66.)))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .when(about, |v| v.top(px(42.)))
                    .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&scrim)
                    .on_press(close),
            )
            .child(
                view()
                    .w_full()
                    .when(scenes, |v|v.w(relative(0.8)))
                    .when(templates,|v|v.w(relative(0.86)))
                    .max_w(px(if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){672.}else if persona{540.}else if page==Assistant && tab>=7{if tab==9{480.}else{460.}}else if intent{512.}else if notice || vision_notice{472.}else if acp_bypass{448.}else if rename_speaker{384.}else if templates{980.}else if scenes{820.}else if model_import || remove_plugin || confirm_plugin_action || remove_provider_modal || content_diag_modal || clear_logs_modal || reset_data_modal || delete_profile_modal{430.}else if update_modal{520.}else if guide{660.}else if position{448.}else if script {
                        600.
                    } else if about {
                        380.
                    } else if page == Settings || page == Models {
                        576.
                    } else if page == History {
                        920.
                    } else {
                        768.
                    }))
                    .h(relative(if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){0.84}else if persona{0.66}else if intent{0.90}else if templates{0.82}else if guide { 0.92 } else if script {
                        0.68
                    } else if about || page == Settings && tab == 2 {
                        1.
                    } else {
                        0.8
                    }))
                    .max_h(move || {
                        Length::from(px(if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){680.}else if persona{560.}else if page==Assistant && tab>=7{crate::interpret::dialog_height(s,tab)}else if intent {if detailed{542.+s.prefs.with(|p|p.intent_scope.ignored.len().min(6)) as f32*34.}else{352.}}else if notice{if (page,tab)==crate::context_panel::REDACTION {212.} else {238.}}else if vision_notice{268.}else if acp_bypass{228.}else if rename_speaker{248.}else if position{216.}else if script {
                            580.
                        } else if about {
                            if s.developer.get() { 504. } else { 462. }
                        } else if page == Settings {
                            match tab {
                                2 => 534.,
                                3 => 348.,
                                10 => 320.,
                                11 | 12 => 205.,
                                13 => 210.,
                                1 if !s.prefs.with(|p| p.polish) => 382.,
                                _ => 446.,
                            }
                        } else if delete_profile_modal {
                            195.
                        } else if page == Models {
                            if model_import { 254. } else if remove_plugin || confirm_plugin_action || remove_provider_modal { 210. } else if llm_picker_modal { 580. } else if custom_provider_modal { 600. } else if tab==3 { 400. } else if tab == 1 { 246. } else if tab>=crate::provider::FIRST {600.} else if tab == 0 { 476. } else { 458. }
                        } else {
                            720.
                        }))
                    })
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(rgb(t.overlay))
                    .shadow(menu_shadow())
                    .bind_opacity(&phase)
                    .bind_scale(&scale)
                    .bind_translate_y(&offset)
                    .when(about, |v| v.child(scroll_fade(s.preview, about::about(s))))
                    .when(!about, |v| {
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(20.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(dynamic(move || {
                                    let heading_text = if guide && lang.get() == 1 {
                                        "Live Interpretation Quick Guide".to_owned()
                                    } else if llm_picker_modal {
                                        if let Some(pid) = s.llm_picker_provider.get() {
                                            let name = s.prefs.with(|p| {
                                                crate::provider::provider_display_name(p, &pid)
                                            });
                                            format!("{name} · 添加大模型")
                                        } else {
                                            title.to_owned()
                                        }
                                    } else {
                                        title.to_owned()
                                    };
                                    line(heading_text, 15., t.fg)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                }))
                                .when(page == History, |v| {
                                    v.child(view().flex_1()).child(secondary(
                                        "历史设置",
                                        move || s.modal.set(Some(crate::history::SETTINGS_DIALOG)),
                                    ))
                                })
                                .when(!position && !remove_plugin && !reset_data_modal,|v|v.child(tool("关闭", CLOSE, close).w(px(26.)).h(px(26.)).element_ref(&close_button)
                        .on_layout(move|_:&Bounds<Points>|{
                            if pending_focus.replace(false) && s.modal.get_untracked()==Some((page,tab)){close_button.focus()}
                        }))),
                        )
                        .when(script, |v| v.child(crate::script::form(s, true)))
                        .when(scenes, |v|v.child(crate::scenes::dialog(s)))
                        .when(templates,|v|v.child(crate::polish_panel::dialog(s)))
                        .when(intent,|v|v.child(crate::intent_panel::dialog(s)))
                        .when(persona, |v| v.child(crate::lexicon_panel::persona_modal(s)))
                        .when(llm_picker_modal, |v| v.child(crate::provider::llm_picker_dialog(s)))
                        .when(!script && !scenes && !templates && !intent && !persona && !llm_picker_modal, |v| {
                            v.child(scroll_fade(
                                s.preview,
                                view()
                                    .px(px(20.))
                                    .py(px(match (page, tab) {
                                        (Settings, 2) => 16.,
                                        (Settings, t) if t < 10 => 4.,
                                        _ => 20.,
                                    }))
                                    .child(if notice{crate::context_panel::dialog(s,(page,tab)==crate::context_panel::REDACTION)}else if position{
                                        view().gap(px(22.)).child(line("当前字幕输出目标为 OBS，因此“位置”和“位置偏移”由 OBS 画布控制。请在 OBS 中选中字幕源后，通过拖动、缩放或变换设置调整位置。", 14., t.muted).line_height(nsh_core::LineHeight::Multiple(1.7)))
                                        .child(view().flex_row().justify_end().child(button("关闭",true,close)))
                                    }else if page == Settings && tab == 2 {
                                        crate::cues::picker(s)
                                    } else if page == Settings && tab == 3 {
                                        crate::cues::sound(s, true)
                                    } else if (page, tab) == crate::history::SETTINGS_DIALOG {
                                        crate::history::settings(s, false)
                                    } else if update_modal {
                                        crate::settings_ext::update_dialog(s)
                                    } else if content_diag_modal {
                                        crate::settings_ext::content_diag_dialog(s)
                                    } else if clear_logs_modal {
                                        crate::settings_ext::clear_logs_dialog(s)
                                    } else if reset_data_modal {
                                        crate::settings_ext::reset_data_dialog(s)
                                    } else if delete_profile_modal {
                                        crate::profile_panel::delete_dialog(s)
                                    } else if page == Settings {
                                        about::environment(s)
                                    } else if guide {
                                        view().child(dynamic(move||crate::interpret::guide(lang.get()==1)))
                                    } else if vision_notice {
                                        crate::template_panel::vision_notice_dialog(s)
                                    } else if acp_bypass {
                                        crate::template_panel::acp_bypass_dialog(s)
                                    } else if rename_speaker {
                                        crate::transcript::rename_speaker_dialog(s)
                                    } else if page==Assistant && tab>=7{crate::interpret::dialog(s,tab)
                                    } else if page == Assistant {
                                        crate::template_panel::manage(s, tab, true)
                                    } else if page == Lexicon && tab == 3 {
                                        crate::snippet_panel::panel(s, true)
                                    } else if custom_provider_modal {
                                        crate::provider::custom_panel(s, true)
                                    } else if remove_provider_modal {
                                        crate::provider::remove_provider_dialog(s)
                                    } else if page == Models && tab == 3 {
                                        crate::plugins::dialog(s)
                                    } else if page == Models && tab == 2 {
                                        crate::provider::directory(s).child(services::list(s))
                                    } else if page == Models && tab == 1 {
                                        panels::model_folder(s)
                                    } else if page == Models && tab>=crate::provider::FIRST {
                                        let all=tab>=crate::provider::FIRST+engine::cloud::PROVIDERS.len();
                                        crate::provider::panel(s,if all{tab-engine::cloud::PROVIDERS.len()}else{tab},all)
                                    } else if page == Models {
                                        services::form(s)
                                    } else {
                                        controls(s, page, tab, false)
                                    }),
                            ))
                        })
                        .when((page,tab)==(Lexicon,1),|v|{
                            let show_toggle=s.page.get_untracked()==Dictation;
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .when(show_toggle,|v|v.child(view().flex_row().items_center().gap(px(8.)).flex_1()
                                    .child(switch("启用本地规则",move||s.prefs.with(|p|p.rules),move||s.prefs.update(|p|p.rules=!p.rules)))
                                    .child(text(move||crate::i18n::t(if s.prefs.with(|p|p.rules){"已开启"}else{"已关闭"}).into_owned()).font_family(FONT).text_size(px(12.)).text_color(rgb(t.muted)))))
                                .child(button("完成",true,close)))
                        })
                        .when((page,tab)==(Lexicon,3),|v|{
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .child(view().flex_row().items_center().gap(px(8.)).flex_1()
                                    .child(switch("启用快捷短语",move||s.prefs.with(|p|p.snippets_enabled),move||s.prefs.update(|p|p.snippets_enabled=!p.snippets_enabled)))
                                    .child(text(move||crate::i18n::t(if s.prefs.with(|p|p.snippets_enabled){"已开启"}else{"已关闭"}).into_owned()).font_family(FONT).text_size(px(12.)).text_color(rgb(t.muted))))
                                .child(button("完成",true,close)))
                        })
                        .when((page,tab)==(Captions,4) || persona,|v|{
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .child(button("完成",true,close)))
                        })
                    .when(guide,|v|v.child(crate::interpret::footer(s,lang)))
                         .when(page==Assistant && tab>=7,|v|v.child(crate::interpret::dialog_footer(s,tab)))
                    }),
            )
            .into_element()
    })
}
