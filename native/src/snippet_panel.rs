use crate::{
    application::Snippet,
    panels::EDIT,
    snippets::{
        self, MAX_CONTENT_CHARS, MAX_SNIPPETS, MAX_TRIGGER_CHARS, MatchKind,
        normalize_shortcut_code, split_aliases, summarize_content,
    },
    state::Studio,
    widgets::*,
};
use nsh_core::{LineHeight, prelude::*};

const PLUS: &str = "M12 5v14M5 12h14";
const TRASH: &str = "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15M10 10v7m4-7v7";
const MONO: &str = MONO_FONT;

const VARS: &[(&str, &str, &str)] = &[
    ("{{date}}", "日期", "当前本地日期，如 2026-12-14"),
    ("{{time}}", "时间", "当前本地时间，如 17:30"),
    ("{{datetime}}", "日期时间", "完整本地日期和时间"),
    ("{{weekday}}", "星期", "中文星期，如 星期一"),
    ("{{clipboard}}", "剪贴板", "当前剪贴板中的纯文本内容"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum EditorMode {
    Create,
    Edit(String),
}

pub fn panel(s: Studio, embedded: bool) -> View {
    let t = theme();
    let popup = s.preview.then(|| std::env::args().nth(11)).flatten();
    let initial_editor = match popup.as_deref() {
        Some("snippet") => Some(EditorMode::Create),
        Some("snippetedit") => s
            .prefs
            .with_untracked(|p| p.snippets.first().map(|item| EditorMode::Edit(item.id.clone()))),
        _ => None,
    };
    let initial_test = if popup.as_deref() == Some("snippettry") {
        "公私第止。".to_owned()
    } else {
        String::new()
    };

    let search = signal(String::new());
    let save_error = signal(String::new());
    let confirm_delete = signal(None::<String>);
    let editor_mode = signal(initial_editor);
    let test_input = signal(initial_test);
    let clip_text = signal(String::new());
    let clip_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));

    // 仅当试一试命中的模板实际引用 {{clipboard}} 且非截图预览时读取剪贴板。
    effect(move || {
        let input = test_input.get();
        let trimmed = input.trim();
        if trimmed.is_empty() || s.preview {
            return;
        }
        let needs_clip = s.prefs.with(|p| {
            snippets::test_match(trimmed, &p.snippets, p.snippets_homophone_match)
                .is_some_and(|hit| snippets::template_uses_clipboard(&hit.snippet.content))
        });
        if !needs_clip {
            return;
        }
        let seq = clip_seq.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
        let clip_seq_async = clip_seq.clone();
        spawn(async move {
            let text = nsh_core::element::clipboard_text().await;
            if clip_seq_async.load(std::sync::atomic::Ordering::Acquire) == seq {
                clip_text.try_set(text);
            }
        });
    });

    let off = move || s.prefs.with(|p| !p.snippets_enabled);
    let open_create = move || {
        save_error.set(String::new());
        if s.prefs.with_untracked(|p| p.snippets.len() >= MAX_SNIPPETS) {
            save_error.set(format!("最多支持 {MAX_SNIPPETS} 条快捷短语"));
            return;
        }
        editor_mode.set(Some(EditorMode::Create));
    };

    let list_header = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .mt(px(20.))
        .mb(px(8.))
        .child(
            text(move || {
                let n = s.prefs.with(|p| p.snippets.len());
                let raw = if n > 0 {
                    format!("短语列表（{n}）")
                } else {
                    "短语列表".into()
                };
                crate::i18n::t(&raw).into_owned()
            })
            .font_family(FONT)
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.subtle)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(when(
                    move || s.prefs.with(|p| !p.snippets.is_empty()),
                    move || {
                        editor(
                            "搜索快捷短语",
                            "搜索触发词或内容…",
                            28.,
                            move || search.get(),
                            move |v| search.set(v.into()),
                        )
                        .w(px(160.))
                        .text_size(px(12.))
                    },
                ))
                .child(
                    primary_face(
                        action("新建短语", open_create)
                            .h(px(28.))
                            .px(px(10.))
                            .gap(px(5.)),
                    )
                    .child(glyph(PLUS, t.control.fg, 13.5))
                    .child(
                        line("新建短语", 12., t.control.fg)
                            .font_weight(FontWeight::MEDIUM),
                    ),
                ),
        );

    let row_ids = computed(move || {
        let q = search.get().trim().to_lowercase();
        s.prefs.with(|p| {
            let ids = p
                .snippets
                .iter()
                .filter(|item| {
                    q.is_empty()
                        || item.trigger.to_lowercase().contains(&q)
                        || item.shortcut_code.to_lowercase().contains(&q)
                        || item.content.to_lowercase().contains(&q)
                        || item.aliases.iter().any(|a| a.to_lowercase().contains(&q))
                })
                .map(|item| item.id.clone())
                .collect::<Vec<_>>();
            (p.snippets.is_empty(), ids)
        })
    });

    let list_body = dynamic(move || {
        let (all_empty, ids) = row_ids.get();
        if all_empty {
            return view()
                .px(px(4.))
                .py(px(14.))
                .child(
                    line("暂无快捷短语。按住快捷键整句说出触发词（如「我的邮箱」），会跳过润色直接展开整段多行内容。", 13., t.subtle)
                        .line_height(LineHeight::Multiple(1.55)),
                )
                .into_element();
        }
        if ids.is_empty() {
            return view()
                .px(px(4.))
                .py(px(14.))
                .child(line("没有匹配的快捷短语", 13., t.subtle))
                .into_element();
        }
        view()
            .children(ids.into_iter().map(move |id| {
                let id_store = stored(id);
                let enabled = computed(move || {
                    let id = id_store.get();
                    s.prefs.with(|p| {
                        p.snippets
                            .iter()
                            .find(|v| v.id == id)
                            .is_some_and(|v| v.enabled)
                    })
                });
                let snapshot = move || {
                    let id = id_store.get();
                    s.prefs
                        .with(|p| p.snippets.iter().find(|v| v.id == id).cloned())
                };
                let label_name = move || {
                    snapshot()
                        .map(|v| {
                            if v.trigger.is_empty() {
                                v.shortcut_code
                            } else {
                                v.trigger
                            }
                        })
                        .unwrap_or_default()
                };
                let code_tip = if cfg!(target_os = "macos") {
                    "打字短码（Windows 内置输入法可用）"
                } else {
                    "在说吧输入法中敲此短码可直接在首位候选展开"
                };

                view()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(12.))
                            .px(px(8.))
                            .py(px(10.))
                            .rounded(px(6.))
                            .hover(move |v| v.bg(t.hover_bg()))
                            .opacity(move || if enabled.get() { 1.0_f32 } else { 0.55_f32 })
                            .child(
                                switch(
                                    "启用快捷短语",
                                    move || enabled.get(),
                                    move || {
                                        save_error.set(String::new());
                                        let id = id_store.get();
                                        s.prefs.update(|p| {
                                            if let Some(entry) =
                                                p.snippets.iter_mut().find(|v| v.id == id)
                                            {
                                                entry.enabled = !entry.enabled;
                                            }
                                        });
                                    },
                                )
                                .label(
                                    crate::i18n::t(&format!(
                                        "启用快捷短语 {}",
                                        untracked(label_name)
                                    ))
                                    .into_owned(),
                                ),
                            )
                            .child(dynamic(move || {
                                let Some(item) = snapshot() else {
                                    return view().flex_1().into_element();
                                };
                                let trigger_label = if item.trigger.is_empty() {
                                    crate::i18n::t("（仅打字短码）").into_owned()
                                } else {
                                    item.trigger.clone()
                                };
                                let summary = summarize_content(&item.content);
                                let extra_aliases = item.aliases.len().saturating_sub(3);
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                raw_line(trigger_label, 13.5, t.fg)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .truncate(),
                                            )
                                            .when(!item.shortcut_code.is_empty(), |v| {
                                                v.child(
                                                    view()
                                                        .px(px(8.))
                                                        .py(px(2.))
                                                        .rounded(px(5.))
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .bg(t.surface_bg())
                                                        .tooltip(line(code_tip, 12., t.fg))
                                                        .child(
                                                            text(item.shortcut_code.clone())
                                                                .font_family(MONO)
                                                                .text_size(px(11.))
                                                                .text_color(rgb(t.accent)),
                                                        ),
                                                )
                                            })
                                            .children(item.aliases.iter().take(3).cloned().map(
                                                move |alias| {
                                                    view()
                                                        .px(px(8.))
                                                        .py(px(2.))
                                                        .rounded(px(5.))
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .bg(t.surface_bg())
                                                        .child(raw_line(alias, 11., t.muted))
                                                },
                                            ))
                                            .when(extra_aliases > 0, |v| {
                                                v.child(line(
                                                    format!("+{extra_aliases}"),
                                                    11.,
                                                    t.faint,
                                                ))
                                            }),
                                    )
                                    .child(raw_line(summary, 12., t.subtle).mt(px(2.)).truncate())
                                    .into_element()
                            }))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        tool("编辑", EDIT, move || {
                                            save_error.set(String::new());
                                            confirm_delete.set(None);
                                            editor_mode.set(Some(EditorMode::Edit(id_store.get())));
                                        })
                                        .label(
                                            crate::i18n::t(&format!(
                                                "编辑 {}",
                                                untracked(label_name)
                                            ))
                                            .into_owned(),
                                        ),
                                    )
                                    .child(
                                        crate::widgets::danger_icon_button("删除", TRASH, 16., move || {
                                            save_error.set(String::new());
                                            confirm_delete.set(Some(id_store.get()));
                                        })
                                        .label(
                                            crate::i18n::t(&format!(
                                                "删除 {}",
                                                untracked(label_name)
                                            ))
                                            .into_owned(),
                                        ),
                                    ),
                            ),
                    )
            }))
            .child(dynamic(move || {
                let Some(id) = confirm_delete.get() else {
                    return view().into_element();
                };
                confirm_modal_overlay(
                    "删除快捷短语",
                    "确定要删除这条快捷短语吗？此操作无法撤销。",
                    "删除",
                    true,
                    move || {
                        confirm_delete.set(None);
                        s.prefs.update(|p| p.snippets.retain(|v| v.id != id));
                    },
                    move || confirm_delete.set(None),
                )
                .into_element()
            }))
            .into_element()
    });

    let try_section = when(
        move || s.prefs.with(|p| !p.snippets.is_empty()),
        move || {
            view()
                .child(group("试一试"))
                .child(
                    view()
                        .gap(px(8.))
                        .px(px(4.))
                        .py(px(4.))
                        .child(editor(
                            "测试快捷短语匹配",
                            "输入一句模拟语音或打字短码（如：呃，我的邮箱啊。 或 yx）",
                            30.,
                            move || test_input.get(),
                            move |v| test_input.set(v.into()),
                        ))
                        .child(dynamic(move || {
                            let raw = test_input.get();
                            let trimmed = raw.trim();
                            if trimmed.is_empty() {
                                return view().into_element();
                            }
                            let clip = if s.preview {
                                "示例剪贴板".to_owned()
                            } else {
                                clip_text.get()
                            };
                            let matched: Option<(MatchKind, String, String)> = s.prefs.with(|p| {
                                snippets::test_match(trimmed, &p.snippets, p.snippets_homophone_match)
                                    .map(|hit| {
                                        let label_trigger = if hit.snippet.trigger.is_empty() {
                                            trimmed.to_owned()
                                        } else {
                                            hit.snippet.trigger.clone()
                                        };
                                        let rendered = snippets::render_content_with(
                                            &hit.snippet.content,
                                            snippets::current_local_datetime(),
                                            move || clip,
                                        );
                                        (hit.kind, label_trigger, rendered)
                                    })
                            });
                            let container = if embedded {
                                view().border_t_1().border_color(rgb(t.line)).pt(px(8.))
                            } else {
                                view()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(t.surface_bg())
                                    .px(px(12.))
                                    .py(px(8.))
                            };
                            match matched {
                                Some((kind, trigger, output)) => container
                                    .child(
                                        line(
                                            format!("{}（{}）", kind.label(), trigger),
                                            12.,
                                            t.success,
                                        )
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(
                                        scroll()
                                            .mt(px(6.))
                                            .max_h(px(144.))
                                            .child(
                                                text(output)
                                                    .font_family(FONT)
                                                    .text_size(px(13.))
                                                    .text_color(rgb(t.fg))
                                                    .line_height(LineHeight::Multiple(1.6)),
                                            ),
                                    )
                                    .into_element(),
                                None => container
                                    .child(line(
                                        "未命中快捷短语（将走正常听写流程）",
                                        12.,
                                        t.subtle,
                                    ))
                                    .into_element(),
                            }
                        })),
                )
        },
    );

    view()
        .child(
            view()
                .opacity(move || {
                    if off() {
                        if embedded { 0.45_f32 } else { 0.40_f32 }
                    } else {
                        1.0_f32
                    }
                })
                .pointer_events(move || {
                    if off() {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    }
                })
                .disabled(off)
                .child(when(
                    move || !save_error.with(String::is_empty),
                    move || {
                        text(move || crate::i18n::t(&save_error.get()).into_owned())
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.err))
                            .mb(px(8.))
                    },
                ))
                .child(
                    row(
                        "整句同音匹配",
                        switch(
                            "整句同音匹配",
                            move || s.prefs.with(|p| p.snippets_homophone_match),
                            move || {
                                save_error.set(String::new());
                                s.prefs.update(|p| {
                                    p.snippets_homophone_match = !p.snippets_homophone_match;
                                });
                            },
                        ),
                    )
                    .tooltip(line(
                        "仅在整句说出触发词时生效：容忍轻微同音错别字（如「开票新息」→「开票信息」）；句中提到绝不误触，两条短语同音碰撞时自动放弃。",
                        12.,
                        t.fg,
                    )),
                )
                .child(list_header)
                .child(list_body)
                .child(try_section),
        )
        .child(dynamic(move || match editor_mode.get() {
            Some(mode) => editor_modal(s, mode, editor_mode),
            None => view().into_element(),
        }))
}

fn editor_modal(s: Studio, mode: EditorMode, open: Signal<Option<EditorMode>>) -> AnyElement {
    let t = theme();
    let existing = match &mode {
        EditorMode::Create => None,
        EditorMode::Edit(id) => s
            .prefs
            .with_untracked(|p| p.snippets.iter().find(|v| v.id == *id).cloned()),
    };
    let is_edit = existing.is_some();
    let editing_id = existing.as_ref().map(|v| v.id.clone());
    let editing_enabled = existing.as_ref().map_or(true, |v| v.enabled);
    let preserved_code = existing
        .as_ref()
        .map(|v| v.shortcut_code.clone())
        .unwrap_or_default();

    let draft_trigger = signal(
        existing
            .as_ref()
            .map(|v| v.trigger.clone())
            .unwrap_or_default(),
    );
    let alias_sep = if crate::i18n::current() == crate::i18n::Locale::En {
        ", "
    } else {
        "、"
    };
    let draft_aliases = signal(
        existing
            .as_ref()
            .map(|v| v.aliases.join(alias_sep))
            .unwrap_or_default(),
    );
    let draft_code = signal(preserved_code.clone());
    let draft_content = signal(
        existing
            .as_ref()
            .map(|v| v.content.clone())
            .unwrap_or_default(),
    );
    let content_ref = element_ref();
    let error = signal(String::new());

    let close = move || open.set(None);
    let save = move || {
        let trigger: String = draft_trigger
            .get_untracked()
            .trim()
            .chars()
            .take(MAX_TRIGGER_CHARS)
            .collect();
        let shortcut_code = if cfg!(target_os = "macos") {
            String::new()
        } else {
            normalize_shortcut_code(&draft_code.get_untracked())
        };
        let content = draft_content.get_untracked();
        if trigger.is_empty() && shortcut_code.is_empty() {
            error.set(
                if cfg!(target_os = "macos") {
                    "请填写语音触发词"
                } else {
                    "请至少填写一个语音触发词或打字短码"
                }
                .into(),
            );
            return;
        }
        if content.trim().is_empty() {
            error.set("请填写展开后的正文内容".into());
            return;
        }
        if content.chars().count() > MAX_CONTENT_CHARS {
            error.set(format!("单条快捷短语正文不能超过 {MAX_CONTENT_CHARS} 个字符"));
            return;
        }
        if editing_id.is_none() && s.prefs.with_untracked(|p| p.snippets.len() >= MAX_SNIPPETS) {
            error.set(format!("最多支持 {MAX_SNIPPETS} 条快捷短语"));
            return;
        }
        let aliases = split_aliases(&draft_aliases.get_untracked(), &trigger);
        let id = editing_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let final_code = if cfg!(target_os = "macos") {
            preserved_code.clone()
        } else {
            shortcut_code
        };
        let entry = Snippet {
            id: id.clone(),
            enabled: editing_enabled,
            trigger,
            aliases,
            shortcut_code: final_code,
            content,
        };
        s.prefs.update(|p| {
            if let Some(pos) = editing_id
                .as_ref()
                .and_then(|eid| p.snippets.iter().position(|v| v.id == *eid))
            {
                p.snippets[pos] = entry;
            } else {
                p.snippets.insert(0, entry);
            }
        });
        open.set(None);
    };

    let prev_focus = capture_focus_origin();
    let modal_ref = element_ref();
    restore_focus_on_unmount(modal_ref, prev_focus);
    let start = if s.preview || reduce_motion() { 1. } else { 0. };
    let scrim = animated_value(start);
    let phase = animated_value(start);
    let offset = animated_value((1. - start) * 8.);
    if start < 1. {
        let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
        let _ = scrim.timing(1., duration(160.), ease);
        let _ = phase.timing(1., duration(180.), ease);
        let _ = offset.timing(0., duration(180.), ease);
    }

    let title = if is_edit {
        "编辑快捷短语"
    } else {
        "新建快捷短语"
    };

    let field_label = move |label: &'static str, tip: Option<&'static str>| {
        let l = line(label, 12., t.muted).font_weight(FontWeight::MEDIUM);
        match tip {
            Some(hint) => l.tooltip(line(hint, 12., t.fg)),
            None => l,
        }
    };

    let aliases_col = view()
        .flex_1()
        .min_w(px(0.))
        .gap(px(6.))
        .child(field_label(
            "别名（选填）",
            Some("可填多个顺口说法，用逗号或顿号分隔，任一命中都会展开。"),
        ))
        .child(editor(
            "别名",
            "如：常用邮箱、发邮箱",
            32.,
            move || draft_aliases.get(),
            move |v| draft_aliases.set(v.into()),
        ));

    let code_col = view()
        .flex_1()
        .min_w(px(0.))
        .gap(px(6.))
        .child(field_label(
            "输入法打字短码（选填）",
            Some("在说吧内置输入法（Beta）中敲此纯字母短码，将在首位候选直接展开；未填短码也可用触发词简拼或全拼唤出。"),
        ))
        .child(
            editor(
                "打字短码",
                "纯字母，如：yx、dz",
                32.,
                move || draft_code.get(),
                move |v| {
                    error.set(String::new());
                    draft_code.set(normalize_shortcut_code(v));
                },
            ),
        );

    overlay()
        .element_ref(&modal_ref)
        .absolute()
        .inset(px(0.))
        .items_center()
        .justify_center()
        .p(px(20.))
        .on_cancel(close)
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                .bind_opacity(&scrim)
                .on_press(close),
        )
        .child(
            view()
                .role(AccessibilityRole::Dialog)
                .label(crate::i18n::t(title).into_owned())
                .w_full()
                .max_w(px(512.))
                .max_h(relative(1.))
                .bg(t.overlay_bg())
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(t.edge))
                .shadow(menu_shadow())
                .bind_opacity(&phase)
                .bind_scale(&phase.mul(0.025).add(0.975))
                .bind_translate_y(&offset)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .px(px(20.))
                        .h(px(52.))
                        .border_b_1()
                        .border_color(rgb(t.line))
                        .child(line(title, 15., t.fg).font_weight(FontWeight::SEMIBOLD).flex_1())
                        .child(tool("关闭", CLOSE, close)),
                )
                .child(
                    scroll()
                        .flex_1()
                        .min_h(px(0.))
                        .child(
                            view()
                                .p(px(20.))
                                .gap(px(16.))
                        .child(
                            view()
                                .gap(px(6.))
                                .child(field_label("语音触发词", None))
                                .child(editor(
                                    "语音触发词",
                                    "如：我的邮箱、开票信息、公司地址",
                                    32.,
                                    move || draft_trigger.get(),
                                    move |v| {
                                        error.set(String::new());
                                        draft_trigger.set(v.into());
                                    },
                                )),
                        )
                        .child(if cfg!(target_os = "macos") {
                            aliases_col
                        } else {
                            view()
                                .flex_row()
                                .gap(px(12.))
                                .child(aliases_col)
                                .child(code_col)
                        })
                        .child(
                            view()
                                .gap(px(6.))
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(field_label(
                                            "展开内容",
                                            Some("支持多行文本与动态变量；命中后跳过智能润色和本地规则，原样上屏。"),
                                        ))
                                        .child(view().flex_row().flex_wrap().items_center().gap(px(4.)).children(
                                            VARS.iter().map(move |&(token, label, hint)| {
                                                action(&format!("插入 {label}"), move || {
                                                    error.set(String::new());
                                                    content_ref.focus();
                                                    content_ref.insert_text(token);
                                                })
                                                .h(px(22.))
                                                .px(px(6.))
                                                .tooltip(line(
                                                    format!("{hint}（插入 {token}）"),
                                                    12.,
                                                    t.fg,
                                                ))
                                                .child(line(format!("+{label}"), 11., t.subtle))
                                            }),
                                        )),
                                )
                                .child(
                                    editor(
                                        "展开内容",
                                        "填写要展开的完整内容，可包含换行或动态变量，如：\n今天是 {{date}}（{{weekday}}）",
                                        148.,
                                        move || draft_content.get(),
                                        move |v| {
                                            error.set(String::new());
                                            draft_content.set(v.into());
                                        },
                                    )
                                    .element_ref(&content_ref),
                                ),
                        )
                        .child(when(
                            move || !error.with(String::is_empty),
                            move || {
                                text(move || crate::i18n::t(&error.get()).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.err))
                            },
                        )),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .px(px(20.))
                        .h(px(52.))
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .child(secondary("取消", close).h(px(26.)))
                        .child(button("保存", true, save).h(px(26.))),
                ),
        )
        .into_element()
}
