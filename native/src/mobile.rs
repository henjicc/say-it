//! 触屏入口不引用桌面窗口、全局按键、子进程或桌面音频运行库。
use super::*;

/// 移动端离线文本处理管线：复用全平台共享的快捷短语整句匹配（含数字 ITN 兜底）与升级版 `rule_table`。
pub fn process_mobile_text(
    prefs: &crate::application::Preferences,
    raw: &str,
) -> Result<String, String> {
    if let Some(matched) = prefs.snippet(raw) {
        return Ok(matched);
    }
    prefs.process(raw)
}

pub fn home(persist: bool, expanded: bool) -> AnyElement {
    let message = signal(String::new());
    let (prefs, _) = settings::preferences(persist, message);
    let input = signal(String::new());
    let output = signal(String::new());
    let rules_open = signal(expanded);
    let bulk_draft = signal(prefs.with_untracked(|p| {
        if !p.substitutions.trim().is_empty() {
            p.substitutions.clone()
        } else {
            crate::rules::serialize(&p.rule_table, true)
        }
    }));
    let bulk_error = signal(String::new());
    let locale = computed(move || {
        let pref = prefs.with(|p| p.ui_locale.clone());
        if !persist && pref == "system" {
            crate::i18n::current()
        } else {
            crate::i18n::resolve(&pref)
        }
    });

    let commit_bulk = move || {
        if !prefs.with_untracked(|p| p.rules) {
            bulk_error.set(String::new());
            return;
        }
        let draft = bulk_draft.get_untracked();
        let is_legacy = prefs.with_untracked(|p| !p.substitutions.trim().is_empty());
        if is_legacy {
            let mut candidate = prefs.get_untracked();
            candidate.substitutions = draft.clone();
            match candidate.text_rules() {
                Ok(_) => {
                    crate::rules::upgrade(&mut candidate);
                    let synced = crate::rules::serialize(&candidate.rule_table, true);
                    prefs.set(candidate);
                    bulk_draft.set(synced);
                    bulk_error.set(String::new());
                }
                Err(err) => {
                    prefs.update(|p| p.substitutions = draft);
                    bulk_error.set(err);
                }
            }
            return;
        }
        let current = prefs.with_untracked(|p| p.rule_table.clone());
        match crate::rules::edited(&draft, true, &current) {
            Ok(next_table) => {
                prefs.update(|p| {
                    p.rule_table = next_table;
                    p.substitutions.clear();
                });
                bulk_error.set(String::new());
            }
            Err(err) => bulk_error.set(err),
        }
    };

    dynamic(move || {
        crate::i18n::set_active(locale.get());
        let t = theme();
        view()
        .flex_col()
        .flex_1()
        .bg(rgb(t.bg))
        .p_safe_area()
        .font_family(FONT)
        .child(
            view()
                .flex_row()
                .items_center()
                .px(px(18.))
                .h(px(56.))
                .border_b_1()
                .border_color(rgb(t.line))
                .gap(px(8.))
                .child(icon(Page::Dictation, t.accent, 20.))
                .child(heading("说吧！"))
                .child(view().flex_1())
                .child(dynamic(move || {
                    button(
                        if rules_open.get() {
                            "完成"
                        } else {
                            "本地规则"
                        },
                        false,
                        move || {
                            reveal();
                            if rules_open.get_untracked() {
                                if prefs.with_untracked(|p| p.rules) {
                                    commit_bulk();
                                    if !bulk_error.with_untracked(String::is_empty) {
                                        return;
                                    }
                                } else {
                                    bulk_error.set(String::new());
                                }
                            } else {
                                bulk_draft.set(prefs.with_untracked(|p| {
                                    if !p.substitutions.trim().is_empty() {
                                        p.substitutions.clone()
                                    } else {
                                        crate::rules::serialize(&p.rule_table, true)
                                    }
                                }));
                                bulk_error.set(String::new());
                            }
                            rules_open.update(|v| *v = !*v);
                        },
                    )
                    .h(px(44.))
                })),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(18.))
                    .child(when(
                        move || rules_open.get(),
                        move || {
                            view()
                                .flex_col()
                                .gap(px(8.))
                                .child(toggle(
                                    "中文数字转写",
                                    move || prefs.with(|p| p.digits),
                                    move || prefs.update(|p| p.digits = !p.digits),
                                ))
                                .child(when(
                                    move || prefs.with(|p| !p.snippets.is_empty()),
                                    move || {
                                        toggle(
                                            "快捷短语整句展开",
                                            move || prefs.with(|p| p.snippets_enabled),
                                            move || {
                                                prefs.update(|p| {
                                                    p.snippets_enabled = !p.snippets_enabled
                                                })
                                            },
                                        )
                                    },
                                ))
                                .child(toggle(
                                    "本地规则替换",
                                    move || prefs.with(|p| p.rules),
                                    move || {
                                        prefs.update(|p| p.rules = !p.rules);
                                        if !prefs.with_untracked(|p| p.rules) {
                                            bulk_error.set(String::new());
                                        }
                                    },
                                ))
                                .child(when(
                                    move || prefs.with(|p| p.rules),
                                    move || {
                                        let placeholder = move || {
                                            if prefs
                                                .with(|p| !p.substitutions.trim().is_empty())
                                            {
                                                "旧版替换表格式有误，修正（查找 → 替换）后将自动升级".to_owned()
                                            } else {
                                                "每行一条：查找词 = 替换词（# 开头停用）".to_owned()
                                            }
                                        };
                                        view()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                editor(
                                                    "本地规则",
                                                    placeholder,
                                                    138.,
                                                    move || bulk_draft.get(),
                                                    move |v| {
                                                        bulk_draft.set(v.into());
                                                        bulk_error.set(String::new());
                                                    },
                                                )
                                                .on_blur(commit_bulk),
                                            )
                                            .child(when(
                                                move || !bulk_error.with(String::is_empty),
                                                move || {
                                                    text(move || {
                                                        crate::i18n::t(&bulk_error.get())
                                                            .into_owned()
                                                    })
                                                        .font_family(FONT)
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(RED))
                                                },
                                            ))
                                    },
                                ))
                        },
                    ))
                    .child(line("原文", 14., t.muted))
                    .child(editor(
                        "原文",
                        "使用系统键盘听写，或粘贴文本",
                        188.,
                        move || input.get(),
                        move |v| input.set(v.into()),
                    ))
                    .child(
                        button("应用本地规则", true, move || {
                            if rules_open.get_untracked() && prefs.with_untracked(|p| p.rules) {
                                commit_bulk();
                                if !bulk_error.with_untracked(String::is_empty) {
                                    message.set(bulk_error.get_untracked());
                                    return;
                                }
                            }
                            match process_mobile_text(
                                &prefs.get_untracked(),
                                &input.get_untracked(),
                            ) {
                                Ok(v) => {
                                    output.set(v);
                                    message.set(String::new())
                                }
                                Err(e) => message.set(e),
                            }
                        })
                        .h(px(46.))
                        .disabled(move || input.with(|v| v.trim().is_empty())),
                    )
                    .child(when(
                        move || !message.get().is_empty(),
                        move || {
                            text(move || crate::i18n::t(&message.get()).into_owned())
                                .font_family(FONT)
                                .text_size(px(14.))
                                .text_color(rgb(RED))
                        },
                    ))
                    .child(row(
                        "处理结果",
                        copy_button(move || output.get_untracked(), message)
                            .w(px(44.))
                            .h(px(44.))
                            .disabled(move || output.with(String::is_empty)),
                    ))
                    .child(editor(
                        "结果",
                        "处理后的文本会显示在这里",
                        180.,
                        move || output.get(),
                        move |v| output.set(v.into()),
                    )),
            ),
        )
    })
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{Preferences, Snippet};

    #[test]
    fn mobile_pipeline_applies_rule_table_and_snippets_with_itn() {
        let mut p = Preferences {
            digits: true,
            rules: true,
            snippets_enabled: true,
            snippets_homophone_match: false,
            rule_table: crate::rules::CATALOG.defaults.clone(),
            ..Default::default()
        };
        p.rule_table = crate::rules::edited("说巴 = 说吧！", true, &p.rule_table).unwrap();
        assert_eq!(process_mobile_text(&p, "说巴不错").unwrap(), "说吧！不错");

        p.snippets.push(Snippet {
            id: "s1".into(),
            trigger: "账号123".into(),
            content: "hello@example.com".into(),
            enabled: true,
            ..Default::default()
        });
        assert_eq!(
            process_mobile_text(&p, "账号一二三").unwrap(),
            "hello@example.com"
        );
    }
}
