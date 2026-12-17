//! 下拉层跟随触发按钮，所在的滚动区只参与按钮本身的排版。
use super::*;
use nsh_core::{
    TransformOrigin,
    element::input,
    overlay::{Align, Placement},
};

#[derive(Clone, Copy, PartialEq)]
struct Position {
    width: f32,
    limit: f32,
    up: bool,
}

fn position(top: f32, bottom: f32, height: f32, search: bool, model: bool) -> (bool, f32) {
    let below = (height - bottom - 14.).max(0.);
    let above = (top - 14.).max(0.);
    let (preferred, min) = if model {
        (440., 440.)
    } else if search {
        (366., 154.)
    } else {
        (312., 110.)
    };
    let up = below < min && above > below;
    (up, if up { above } else { below }.min(preferred))
}

fn label(value: &str) -> &str {
    if value.is_empty() {
        "系统默认"
    } else {
        value
    }
}

fn next_option(ids: &[usize], cursor: Option<usize>, forward: bool) -> Option<usize> {
    let pos = cursor.and_then(|id| ids.iter().position(|v| *v == id));
    match pos {
        None if forward => ids.first().copied(),
        None => ids.last().copied(),
        Some(i) => Some(
            ids[if forward {
                (i + 1) % ids.len()
            } else {
                (i + ids.len() - 1) % ids.len()
            }],
        ),
    }
}

fn matches(entries: &[String], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter_map(|(i, v)| label(v).to_lowercase().contains(&needle).then_some(i))
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Picker {
    Microphone,
    Language,
    Font,
    Anchor,
    HistoryType,
    HistoryStatus,
    Asr,
    Polish,
    Usage(engine::Task),
}
pub const HISTORY_TYPES: [&str; 9] = [
    "全部类型",
    "语音输入",
    "翻译输入",
    "选区编辑",
    "智能助手",
    "字幕工具",
    "录音转写",
    "智能润色",
    "会议纪要",
];
pub const HISTORY_STATUS: [&str; 4] = ["全部状态", "已完成", "失败", "已取消"];
const ANCHORS: [&str; 3] = ["屏幕底部", "屏幕中部", "屏幕顶部"];
pub const FONTS: [&str; 4] = if cfg!(windows) {
    ["Microsoft YaHei", "SimHei", "KaiTi", "Segoe UI"]
} else {
    [
        "PingFang SC",
        "Hiragino Sans GB",
        "Heiti SC",
        "Helvetica Neue",
    ]
};
fn local_supported(s: Studio, task: engine::Task) -> bool {
    task != engine::Task::Ask
        && (task == engine::Task::Polish || s.available.get().1 == engine::Model::Current)
}
impl Picker {
    fn title(self) -> &'static str {
        match self {
            Self::Microphone => "麦克风",
            Self::Language => "翻译成",
            Self::Font => "字体",
            Self::Anchor => "位置",
            Self::HistoryType => "任务类型",
            Self::HistoryStatus => "结果状态",
            Self::Asr => "识别模型",
            Self::Polish => "润色模型",
            Self::Usage(task) => task.usage(),
        }
    }
    fn current(self, s: Studio) -> String {
        match self {
            Self::Microphone => s.prefs.with(|p| p.mic.clone()),
            Self::HistoryType => HISTORY_TYPES[s.history_kind.get()].into(),
            Self::HistoryStatus => HISTORY_STATUS[s.history_status.get()].into(),
            Self::Anchor => s.prefs.with(|p| ANCHORS[p.style.position].into()),
            Self::Font => s.prefs.with(|p| FONTS[p.style.font].into()),
            Self::Language => s.prefs.with(|p| application::LANGUAGES[p.language].into()),
            Self::Asr if s.available.get().0 => "Paraformer Online".into(),
            Self::Usage(task) => s
                .prefs
                .with(|p| p.service(task).map(application::Service::title))
                .unwrap_or_else(|| {
                    if !local_supported(s, task) {
                        String::new()
                    } else {
                        Self::Polish.current(s)
                    }
                }),
            Self::Polish if s.available.get().1 != engine::Model::Missing => {
                "SayIt Polish 4B".into()
            }
            _ => String::new(),
        }
    }
    fn options(self, s: Studio) -> Result<Vec<String>, String> {
        match self {
            Self::Microphone => {
                #[cfg(windows)]
                if s.preview {
                    return Ok(screenshot::devices());
                }
                let mut items = engine::microphones()?;
                items.insert(0, String::new());
                Ok(items)
            }
            Self::HistoryType => Ok(HISTORY_TYPES.map(str::to_owned).to_vec()),
            Self::HistoryStatus => Ok(HISTORY_STATUS.map(str::to_owned).to_vec()),
            Self::Anchor => Ok(ANCHORS.map(String::from).to_vec()),
            Self::Font => Ok(FONTS.map(String::from).to_vec()),
            Self::Language => Ok(application::LANGUAGES.map(String::from).to_vec()),
            Self::Usage(task) => {
                let mut list = if !local_supported(s, task) {
                    Vec::new()
                } else {
                    Self::Polish.options(s)?
                };
                list.extend(s.prefs.with(|p| {
                    p.services
                        .iter()
                        .map(application::Service::title)
                        .collect::<Vec<_>>()
                }));
                Ok(list)
            }
            Self::Asr | Self::Polish => {
                // 本地引擎按目录识别每类唯一可用的模型。
                let name = self.current(s);
                Ok(if name.is_empty() { vec![] } else { vec![name] })
            }
        }
    }
    fn choose(self, s: Studio, index: usize, entries: Signal<Vec<String>>) {
        match self {
            Self::Microphone => s
                .prefs
                .update(|p| p.mic = entries.with_untracked(|items| items[index].clone())),
            Self::HistoryType => s.history_kind.set(index),
            Self::HistoryStatus => s.history_status.set(index),
            Self::Anchor => s.prefs.update(|p| p.style.position = index),
            Self::Font => s.prefs.update(|p| p.style.font = index),
            Self::Language => s.prefs.update(|p| p.language = index),
            Self::Usage(task) => s.prefs.update(|p| {
                if let Some(service) = p
                    .services
                    .iter()
                    .find(|v| entries.with_untracked(|list| v.title() == list[index]))
                {
                    p.routes.insert(task.usage().to_owned(), service.id.clone());
                } else {
                    p.routes.remove(task.usage());
                }
            }),
            Self::Asr | Self::Polish => {}
        }
    }
}

pub fn dropdown(s: Studio, kind: Picker) -> View {
    let name = kind.title();
    let standalone = matches!(kind, Picker::HistoryType | Picker::HistoryStatus);
    let model = matches!(kind, Picker::Asr | Picker::Polish | Picker::Usage(_));
    let (enter_ms, leave_ms) = if model { (220., 170.) } else { (150., 115.) };
    let t = theme();
    let anchor = element_ref();
    let selected = computed(move || kind.current(s));
    let entries = signal(Vec::<String>::new());
    let opened = signal(false);
    let place = signal(None::<Position>);
    let query = signal(String::new());
    let filter = signal(0usize);
    let provider = signal(0usize);
    let sources = if matches!(kind, Picker::Usage(_)) {
        &["全部", "本地模型", "大模型服务"][..]
    } else {
        &["全部", "本地模型"][..]
    };
    let source_of = move |v: &str| {
        if matches!(kind, Picker::Usage(_)) && v != "SayIt Polish 4B" {
            2
        } else {
            1
        }
    };
    let candidates = computed(move || {
        let query = query.get();
        entries.with(|items| {
            if !model {
                return matches(items, &query);
            }
            let needle = query.trim().to_lowercase();
            items
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let source = source_of(v);
                    (filter.get() != 2
                        && (sources[source].contains(&needle)
                            || v.to_lowercase().contains(&needle)))
                    .then_some(i)
                })
                .collect()
        })
    });
    let count = move |i: usize| {
        candidates
            .get()
            .into_iter()
            .filter(|&id| i == 0 || entries.with(|items| source_of(&items[id]) == i))
            .collect::<Vec<_>>()
    };
    let visible = computed(move || count(provider.get()));
    let searchable = computed(move || {
        kind == Picker::Microphone
            && entries.with(|items| items.iter().filter(|v| !v.is_empty()).count() > 5)
    });
    let pending = signal(None::<usize>);
    let cursor = computed(move || {
        let ids = visible.get();
        let current = selected.get();
        pending
            .get()
            .filter(|i| ids.contains(i))
            .or_else(|| entries.with(|items| ids.iter().find(|&&i| items[i] == current).copied()))
    });
    let open = move || match kind.options(s) {
        Ok(items) => {
            pending.set(None);
            filter.set(0);
            provider.set(0);
            entries.set(items);
            query.set(String::new());
            opened.set(true);
        }
        Err(e) => s.message.set(e),
    };
    let close = move || opened.set(false);
    let commit = move |i: usize| {
        kind.choose(s, i, entries);
        close();
        anchor.focus();
    };
    let submit = move || {
        if !opened.get_untracked() {
            return;
        }
        if let Some(id) = cursor
            .get_untracked()
            .or_else(|| visible.get_untracked().first().copied())
        {
            commit(id)
        }
    };
    let toggle = move || {
        if opened.get_untracked() {
            close()
        } else {
            open()
        }
    };
    let advance = move |forward: bool| {
        if !opened.get_untracked() {
            open();
            return;
        }
        let ids = visible.get_untracked();
        if ids.is_empty() {
            return;
        }
        let next = next_option(&ids, cursor.get_untracked(), forward);
        pending.set(next);
    };
    let size_menu = move || {
        let viewport = window();
        let height = viewport.height.0;
        let search = searchable.get();
        let font = format!("13px {FONT}");
        let natural = entries.with(|items| {
            items
                .iter()
                .map(|v| measure_text(&font, label(v)).0.ceil() + 48.)
                .fold(0., f32::max)
        });
        spawn(async move {
            if let Some(m) = anchor.measure().await {
                if !opened.get_untracked() {
                    return;
                }
                let (up, limit) = position(
                    m.page.y.0,
                    m.page.y.0 + m.frame.size.height.0,
                    height,
                    search,
                    model,
                );
                let width = if model {
                    640f32.min(viewport.width.0 - 16.)
                } else {
                    natural
                        .min(m.page.x.0 + m.frame.size.width.0 - 8.)
                        .max(m.frame.size.width.0)
                };
                place.set(Some(Position { width, limit, up }));
            }
        });
    };
    effect(move || {
        if opened.get() {
            size_menu()
        } else if place.get_untracked().is_some() {
            let ms = duration(leave_ms);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if !opened.get_untracked() {
                    place.set(None)
                }
            });
        }
    });
    effect(move || {
        if !s.preview && opened.get() && desk::window_state().is_some_and(|w| !w.focused) {
            close()
        }
    });
    let trigger = action(name, toggle)
        .element_ref(&anchor)
        .role(AccessibilityRole::Combobox)
        .accessibility_state(move || AccessibilityState {
            expanded: Some(opened.get()),
            has_popup: true,
            ..Default::default()
        })
        .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
            "ArrowDown" | "ArrowUp" if !opened.get_untracked() => open(),
            "Enter" if opened.get_untracked() => submit(),
            _ => {}
        })
        .on_layout(move |_: &Bounds<Points>| {
            if opened.get_untracked() {
                size_menu()
            }
        })
        .gap(px(12.))
        .px(px(12.))
        .max_w(relative(0.68))
        .border_1()
        .bg(move || -> AdaptiveColor {
            if opened.get() {
                rgb(t.well).into()
            } else {
                rgba(0).into()
            }
        })
        .border_color(move || -> AdaptiveColor {
            if opened.get() {
                rgb(t.line).into()
            } else {
                rgba(0).into()
            }
        })
        .hover(move |v| v.bg(rgb(t.well)).border_color(rgb(t.line)))
        .when(model, |v| v.child(icon(Page::Models, t.subtle, 15.)))
        .child(
            text(move || {
                selected.with(|v| {
                    if model && v.is_empty() {
                        "请选择模型".into()
                    } else {
                        label(v).to_owned()
                    }
                })
            })
            .font_family(FONT)
            .text_size(px(13.))
            .text_color(rgb(t.fg))
            .min_w(px(0.))
            .truncate(),
        )
        .child(
            view()
                .flex_none()
                .transition_transform()
                .duration(duration(200.))
                .rotate(move || deg(if opened.get() { 180. } else { 0. }))
                .child(glyph(DOWN, t.muted, 16.)),
        );
    #[cfg(windows)]
    if s.preview && screenshot::popup(kind) {
        open();
    }
    view()
        .flex_col()
        .child(if standalone {
            trigger
                .w(px(142.))
                .max_w(px(142.))
                .justify_between()
                .bg(rgb(t.surface))
                .border_color(rgb(t.line))
        } else {
            row(name, trigger)
        })
        .child(dynamic(move || {
            let Some(pos) = place.get() else {
                return view().h(px(0.)).into_element();
            };
            let phase = animated_value(if s.preview || reduce_motion() { 1. } else { 0. });
            effect(move || {
                if opened.get() {
                    let _ =
                        phase.timing(1., duration(enter_ms), Easing::Bezier(0.22, 1., 0.36, 1.));
                } else {
                    let _ = phase.timing(0., duration(leave_ms), Easing::Bezier(0.4, 0., 1., 1.));
                }
            });
            let search = searchable.get();
            {
                for (key, forward) in [("down", true), ("up", false)] {
                    on_key_with(
                        key,
                        KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            ..Default::default()
                        },
                        move |_| {
                            if opened.get_untracked() {
                                advance(forward)
                            }
                        },
                    );
                }
            }
            let list = view()
                .flex_col()
                .p(px(if model { 8. } else { 4. }))
                .child(dynamic(move || {
                    let ids = visible.get();
                    let items = entries.get();
                    let current = selected.get();
                    let highlighted = cursor.get();
                    view()
                        .flex_col()
                        .when(model && !ids.is_empty(), |v| {
                            v.child(
                                view()
                                    .h(px(30.))
                                    .px(px(12.))
                                    .gap(px(6.))
                                    .items_center()
                                    .flex_row()
                                    .child(icon(Page::Models, t.subtle, 14.))
                                    .child(line(sources[provider.get()], 12., t.subtle)),
                            )
                        })
                        .when(ids.is_empty(), |v| {
                            v.child(view().px(px(12.)).py(px(8.)).child(line(
                                if model {
                                    "没有符合条件的模型"
                                } else {
                                    "无匹配结果"
                                },
                                13.,
                                t.muted,
                            )))
                        })
                        .children(ids.into_iter().map(|i| {
                            let active = highlighted == Some(i);
                            let title = label(&items[i]);
                            let option = element_ref();
                            action(title, move || commit(i))
                                .role(AccessibilityRole::Option)
                                .accessibility_state(AccessibilityState {
                                    selected: items[i] == current,
                                    ..Default::default()
                                })
                                .element_ref(&option)
                                .when(active, |v| {
                                    v.on_layout(move |_: &Bounds<Points>| {
                                        option.reveal(
                                            nsh_core::RevealOptions::default()
                                                .vertical(nsh_core::ScrollAlignment::Nearest)
                                                .animated(false),
                                        )
                                    })
                                })
                                .h(px(if model { 36. } else { 32. }))
                                .rounded(px(if model { 6. } else { 4. }))
                                .gap(px(12.))
                                .justify_start()
                                .when(active, |v| {
                                    v.bg(rgb(accent())).hover(|v| v.bg(rgb(accent())))
                                })
                                .when(!active, |v| v.hover(move |v| v.bg(rgb(t.soft))))
                                .child(
                                    line(title, 13., if active { 0xffffff } else { t.muted })
                                        .min_w(px(0.))
                                        .truncate()
                                        .flex_1(),
                                )
                                .when(kind == Picker::Asr, |v| {
                                    v.child(
                                        view()
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgb(0xffffff))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .child(line("实时", 11., 0xffffff)),
                                    )
                                })
                                .when(active && !model, |v| {
                                    v.child(
                                        view().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(0xffffff)),
                                    )
                                })
                        }))
                }));
            let panel = view()
                .flex_col()
                .when(!model && pos.up, |v| v.flex_col_reverse())
                .role(AccessibilityRole::Listbox)
                .label(name)
                .w_full()
                .h_full()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(rgb(if model {
                    t.overlay
                } else if dark() {
                    0x1f1f1f
                } else {
                    t.surface
                }))
                .shadow(menu_shadow())
                .transform_origin(TransformOrigin {
                    y: relative(if pos.up { 1. } else { 0. }).into(),
                    ..Default::default()
                })
                .bind_opacity(&phase)
                .when(!model, |v| {
                    v.bind_translate_y(&phase.mul(4.).add(-4.))
                        .bind_scale(&phase.mul(0.02).add(0.98))
                })
                .when(model, |v| {
                    let shift = if pos.up { 10. } else { -10. };
                    v.bind_translate_y(&phase.mul(-shift).add(shift))
                        .bind_transform(
                            nsh_core::TransformKind::ScaleX,
                            &phase.mul(0.015).add(0.985),
                        )
                        .bind_transform(nsh_core::TransformKind::ScaleY, &phase.mul(0.06).add(0.94))
                })
                .when(search && !model, |v| {
                    v.child(
                        view()
                            .flex_none()
                            .p(px(4.))
                            .border_color(rgb(t.line))
                            .when(pos.up, |v| v.border_t_1())
                            .when(!pos.up, |v| v.border_b_1())
                            .child(
                                input()
                                    .label("搜索麦克风")
                                    .placeholder("搜索麦克风…")
                                    .auto_focus(!s.preview)
                                    .value(move || query.get())
                                    .on_change(move |v: &str| {
                                        pending.set(None);
                                        query.set(v.into())
                                    })
                                    .on_submit(move |_: &str| submit())
                                    .font_family(FONT)
                                    .text_size(px(13.))
                                    .text_color(rgb(t.fg))
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(4.))
                                    .bg(rgb(t.surface))
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .focus(move |v| v.border_color(rgb(t.accent))),
                            ),
                    )
                });
            let list = scroll().flex_1().min_h(px(0.)).child(list);
            let panel =
                if !model {
                    panel.child(list)
                } else {
                    let compact = pos.width < 500.;
                    let sources =
                        scroll()
                            .flex_none()
                            .w(px(if compact { 116. } else { 160. }))
                            .border_r_1()
                            .border_color(rgb(t.line))
                            .child(view().p(px(8.)).children(
                                sources.iter().copied().enumerate().map(|(i, title)| {
                                    dynamic(move || {
                                        let active = i == provider.get();
                                        action(title, move || {
                                            pending.set(None);
                                            provider.set(i)
                                        })
                                        .gap(px(8.))
                                        .h(px(32.))
                                        .when(active, |v| v.bg(rgb(t.hover)))
                                        .when(!compact, |v| {
                                            v.child(glyph(
                                                if i == 0 {
                                                    GRID
                                                } else {
                                                    icon_path(Page::Models)
                                                },
                                                t.subtle,
                                                14.,
                                            ))
                                        })
                                        .child(
                                            line(title, 13., if active { t.fg } else { t.muted })
                                                .flex_1(),
                                        )
                                        .child(
                                            text(move || count(i).len().to_string())
                                                .font_family(FONT)
                                                .text_size(px(12.))
                                                .text_color(rgb(t.subtle)),
                                        )
                                    })
                                }),
                            ));
                    panel
                        .child(
                            view()
                                .p(px(12.))
                                .flex_row()
                                .gap(px(8.))
                                .items_center()
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .relative()
                                        .justify_center()
                                        .child(
                                            input()
                                                .label("搜索模型")
                                                .placeholder(if compact {
                                                    "搜索模型…"
                                                } else {
                                                    "搜索模型名称或供应商…"
                                                })
                                                .auto_focus(!s.preview)
                                                .value(move || query.get())
                                                .on_change(move |v: &str| {
                                                    pending.set(None);
                                                    query.set(v.into())
                                                })
                                                .on_submit(move |_: &str| submit())
                                                .font_family(FONT)
                                                .text_size(px(13.))
                                                .text_color(rgb(t.fg))
                                                .h(px(32.))
                                                .pl(px(36.))
                                                .pr(px(8.))
                                                .rounded(px(6.))
                                                .bg(rgb(t.surface))
                                                .border_1()
                                                .border_color(rgb(t.edge))
                                                .focus(move |v| v.border_color(rgb(t.accent))),
                                        )
                                        .child(
                                            view()
                                                .absolute()
                                                .left(px(12.))
                                                .pointer_events(PointerEvents::None)
                                                .child(glyph(
                                                    "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0m-2 6 6 6",
                                                    t.faint,
                                                    16.,
                                                )),
                                        ),
                                )
                                .when(kind == Picker::Asr, |v| {
                                    v.child(
                                        segments(
                                            &["全部", "实时", "非实时"],
                                            move || filter.get(),
                                            move |i| {
                                                pending.set(None);
                                                filter.set(i)
                                            },
                                        )
                                        .w(px(if compact { 160. } else { 184. })),
                                    )
                                }),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.))
                                .flex_row()
                                .child(sources)
                                .child(list),
                        )
                        .child(
                            view()
                                .flex_row()
                                .px(px(10.))
                                .py(px(8.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .child(button("管理模型", false, move || {
                                    close();
                                    s.go(Page::Models)
                                })),
                        )
                };
            overlay()
                .anchor(&anchor)
                .align(Align::End)
                .placement(if pos.up {
                    Placement::Top
                } else {
                    Placement::Bottom
                })
                .offset(px(6.))
                .margin(px(8.))
                .w(px(pos.width))
                .h(move || {
                    Length::from(px(if model {
                        pos.limit
                    } else {
                        (visible.get().len().max(1) as f32 * 32.
                            + 10.
                            + if search { 39. } else { 0. })
                        .min(pos.limit)
                    }))
                })
                .closing(move || !opened.get())
                .pointer_events(move || {
                    if opened.get() {
                        PointerEvents::Auto
                    } else {
                        PointerEvents::None
                    }
                })
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus()
                })
                .child(panel)
                .into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_menu_prefers_below_until_search_and_results_no_longer_fit() {
        assert_eq!(position(300., 330., 500., true, false), (false, 156.));
        assert_eq!(position(300., 330., 480., true, false), (true, 286.));
        assert_eq!(position(300., 330., 480., false, false), (false, 136.));
    }
    #[test]
    fn tall_model_picker_uses_the_larger_side_when_space_is_limited() {
        assert_eq!(position(340., 370., 600., true, true), (true, 326.));
        assert_eq!(position(120., 150., 720., true, true), (false, 440.));
    }
    #[test]
    fn menu_navigation_tracks_highlight_in_the_filtered_list() {
        let ids = [2, 5, 6];
        assert_eq!(super::next_option(&ids, Some(2), true), Some(5));
        assert_eq!(super::next_option(&ids, Some(2), false), Some(6));
        assert_eq!(super::next_option(&[], None, false), None);
    }
    #[test]
    fn filtered_options_keep_their_original_indices() {
        let items = vec![String::new(), "USB Mic".into(), "Virtual".into()];
        assert_eq!(matches(&items, " usb "), vec![1]);
        assert_eq!(matches(&items, "系统"), vec![0]);
    }
}
