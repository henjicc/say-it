use super::*;
use engine::Task;
use picker::{Picker, dropdown};
use templates::LIMIT;
#[derive(Clone, Copy)]
pub struct Trial {
    selection: Signal<String>,
    instruction: Signal<String>,
    pub result: Signal<String>,
}
impl Trial {
    pub fn new(i: usize) -> Self {
        Self {
            selection: signal(
                "明天下午把新版方案发给客户，内容要写清楚，但是不要承诺具体上线日期。".into(),
            ),
            instruction: signal(
                [
                    "Please send the updated proposal tomorrow afternoon.",
                    "改成一封简洁、专业的邮件",
                    "这段话有哪些潜在风险？",
                ][i]
                    .into(),
            ),
            result: signal(String::new()),
        }
    }
    pub fn input(self, tab: usize) -> (String, String) {
        let instruction = self.instruction.get_untracked();
        let selection = self.selection.get_untracked();
        Task::assistant(tab)
            .expect("助手任务")
            .input(selection, instruction)
    }
    fn panel(self, s: Studio, tab: usize) -> View {
        let t = theme();
        let field = move |title: &str, value: Signal<String>, h| {
            view()
                .gap(px(6.))
                .mt(px(12.))
                .child(line(title, 13., t.fg))
                .child(editor(
                    title,
                    "",
                    h,
                    move || value.get(),
                    move |v| value.set(v.into()),
                ))
        };
        view()
            .child(group("试运行").tooltip(line(
                "只在这里显示结果，不会输入到其他软件，也不保存到历史。",
                12.,
                t.fg,
            )))
            .when(tab != 0, |v| {
                v.child(field(
                    if tab == 1 {
                        "模拟选中文本"
                    } else {
                        "模拟选区（可留空）"
                    },
                    self.selection,
                    100.,
                ))
            })
            .child(field(
                ["模拟口述内容", "模拟语音指令", "模拟问题"][tab],
                self.instruction,
                78.,
            ))
            .child(
                view()
                    .mt(px(12.))
                    .flex_row()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .child(line("试运行可能产生服务费用。", 12., t.subtle))
                    .child(dynamic(move || {
                        if s.trial.get() == Some(tab) {
                            stop_button("取消处理", 28., move || s.stop())
                        } else {
                            button("运行测试", true, move || s.test_assistant(tab))
                                .h(px(28.))
                                .disabled(move || {
                                    s.busy.get().is_some()
                                        || self.instruction.with(|v| v.trim().is_empty())
                                        || tab == 1 && self.selection.with(|v| v.trim().is_empty())
                                })
                        }
                    })),
            )
            .child(when(
                move || !self.result.with(String::is_empty),
                move || {
                    view().child(group("模型结果")).child(
                        editor("模型结果", "", 154., move || self.result.get(), |_| {})
                            .readonly(true),
                    )
                },
            ))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    Reset,
    Delete,
}

fn picker_row(s: Studio, tab: usize, confirm: Option<Signal<Option<Confirm>>>) -> View {
    let c = move || s.prefs.with(|p| p.assistant.templates[tab].items.len());
    let name = if confirm.is_some() {
        "当前模板"
    } else {
        "任务模板"
    };
    let task = Task::assistant(tab).expect("助手功能");
    view()
        .child(row(
            name,
            view()
                .flex_row()
                .items_center()
                .max_w(relative(0.76))
                .gap(px(6.))
                .child(dropdown(s, Picker::Template(tab)).min_w(px(0.)))
                .child(if let Some(confirm) = confirm {
                    action("删除当前模板", move || {
                        confirm.set(Some(Confirm::Delete))
                    })
                    .flex_none()
                    .h(px(28.))
                    .disabled(move || c() <= 1)
                    .child(glyph(
                        "M3 6H21M9 6V3H15V6M5 6L6 21H18L19 6M10 10V17M14 10V17",
                        theme().muted,
                        14.,
                    ))
                    .child(line("删除", 12., theme().muted))
                } else {
                    button("管理", false, move || {
                        s.modal.set(Some((Page::Assistant, tab)))
                    })
                    .flex_none()
                }),
        ))
        .child(when(
            move || {
                task != Task::Ask
                    && s.prefs.with(|p| p.service(task).is_none())
                    && (s.local_status(Some(task)) == engine::Model::Current
                        || task == Task::Translate
                            && s.prefs.with(|p| p.dedicated_translation().is_some()))
            },
            move || {
                line(
                    if tab == 1 {
                        "本地整理模型不使用模板，换成大模型后生效。"
                    } else {
                        "专用翻译模型不使用模板，换成大模型后生效。"
                    },
                    12.,
                    theme().muted,
                )
            },
        ))
}

pub fn manage(s: Studio, tab: usize, modal: bool) -> View {
    let t = theme();
    let active = computed(move || s.prefs.with(|p| p.assistant.templates[tab].active));
    let count = computed(move || s.prefs.with(|p| p.assistant.templates[tab].items.len()));
    let trash = computed(move || {
        s.prefs.with(|p| {
            p.assistant.templates[tab]
                .trash
                .iter()
                .map(templates::Template::label)
                .collect::<Vec<_>>()
        })
    });
    let confirm = signal(None);
    effect(move || {
        let _ = active.get();
        let _ = count.get();
        confirm.set(None)
    });
    let full = move || count.get() >= LIMIT;
    view()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .justify_between()
                .items_center()
                .mt(px(if modal { 0. } else { 30. }))
                .mb(px(6.))
                .child(group("任务模板").pt(px(0.)))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            text(move || format!("{} / {LIMIT}", count.get()))
                                .font_family(FONT)
                                .text_size(px(12.))
                                .text_color(rgb(t.subtle)),
                        )
                        .child(
                            button("＋ 新建", false, move || {
                                s.prefs.update(|p| p.assistant.templates[tab].create())
                            })
                            .disabled(full),
                        )
                        .child(
                            action("恢复默认", move || confirm.set(Some(Confirm::Reset)))
                                .disabled(move || {
                                    s.prefs.with(|p| {
                                        p.assistant.templates[tab].original(tab).is_none()
                                    })
                                })
                                .child(glyph(UNDO, t.muted, 14.))
                                .child(line("恢复默认", 12., t.muted)),
                        ),
                ),
        )
        .child(picker_row(s, tab, Some(confirm)))
        .child(dynamic(move || {
            let Some(op) = confirm.get() else {
                return view();
            };
            let name = s.prefs.with(|p| {
                let c = &p.assistant.templates[tab];
                c.label(c.active)
            });
            let (detail, label) = match op {
                Confirm::Delete => (
                    s.prefs
                        .with(|p| p.assistant.templates[tab].delete_message()),
                    "确认删除",
                ),
                Confirm::Reset => (
                    format!("将把“{name}”恢复为内置内容，当前改动会被覆盖。"),
                    "恢复",
                ),
            };
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .py(px(8.))
                .child(line(detail, 12., t.fg).min_w(px(0.)))
                .child(button("取消", false, move || confirm.set(None)))
                .child(button(label, true, move || {
                    confirm.set(None);
                    s.prefs.update(|p| {
                        let c = &mut p.assistant.templates[tab];
                        match op {
                            Confirm::Delete => c.delete(),
                            Confirm::Reset => {
                                if let Some(v) = c.original(tab) {
                                    *c.editing() = v
                                }
                            }
                        }
                    })
                }))
        }))
        .child(row(
            "模板名称",
            editor(
                "模板名称",
                "",
                32.,
                move || {
                    s.prefs
                        .with(|p| p.assistant.templates[tab].current().name.clone())
                },
                move |v| {
                    s.prefs
                        .update(|p| p.assistant.templates[tab].editing().name = v.into())
                },
            )
            .max_length(80u32)
            .max_w(relative(0.68))
            .w(px(256.))
            .text_right()
            .text_size(px(13.))
            .bg(rgba(0))
            .border_color(rgba(0)),
        ))
        .child(
            view()
                .mt(px(12.))
                .gap(px(8.))
                .child(line("任务提示词", 13., t.fg).tooltip(line(
                    "写下你希望如何处理文字，例如语气、语言和篇幅。",
                    12.,
                    t.fg,
                )))
                .child(
                    editor(
                        "任务提示词",
                        "",
                        184.,
                        move || {
                            s.prefs
                                .with(|p| p.assistant.templates[tab].current().prompt.clone())
                        },
                        move |v| {
                            s.prefs
                                .update(|p| p.assistant.templates[tab].editing().prompt = v.into())
                        },
                    )
                    .max_length(12000u32)
                    .text_size(px(13.)),
                ),
        )
        .child(dynamic(move || {
            let deleted = trash.get();
            view()
                .when(!deleted.is_empty(), |v| v.child(group("模板回收站")))
                .children(deleted.into_iter().enumerate().map(move |(i, name)| {
                    row(
                        &name,
                        button("恢复", false, move || {
                            s.prefs.update(|p| p.assistant.templates[tab].restore(i))
                        })
                        .disabled(full),
                    )
                }))
        }))
        .when(modal, |v| {
            v.child(
                view()
                    .items_end()
                    .mt(px(18.))
                    .child(button("完成", true, move || s.modal.set(None))),
            )
        })
}
#[cfg(windows)]
fn capabilities(s: Studio) -> View {
    let t = theme();
    let badge = move |path: &str, active: bool, hint: String| {
        view()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(6.))
            .items_center()
            .justify_center()
            .focusable(true)
            .label(hint.clone())
            .tooltip(line(hint, 12., t.fg))
            .transition_colors()
            .duration(duration(FAST))
            .bg(rgb(if active { t.soft } else { t.well }))
            .when(!active, |v| v.opacity(0.55))
            .child(glyph(path, if active { t.accent } else { t.subtle }, 14.))
    };
    view().child(when(move||s.prefs.with(|p|p.voice().is_some()),move||{
        row("自动启用能力",dynamic(move||{
            let level=s.prefs.with(|p|p.assistant.reasoning);
            view().flex_row().gap(px(6.))
                .child(badge("M12 5a3 3 0 0 0-6 0 4 4 0 0 0-2 6 4 4 0 0 0 1 6 4 4 0 0 0 7 2V5a3 3 0 0 1 6 0 4 4 0 0 1 2 6 4 4 0 0 1-1 6 4 4 0 0 1-7 2M6 5v2m12-2v2M8 13a4 4 0 0 0 4-4 4 4 0 0 0 4 4",level!=services::Thinking::Off,format!("深度思考：{}",level.label())))
                .child(badge("M11 4 5 9H2v6h3l6 5zM15 9a4 4 0 0 1 0 6m3-9a8 8 0 0 1 0 12",true,"语音播报：已自动启用（回答卡片可一键朗读）".into()))
        }))
    }))
}

pub fn controls(s: Studio, tab: usize, pro: bool) -> View {
    let task = Task::assistant(tab).expect("助手功能");
    let body = view()
        .child(shortcuts::assistant_row(s, tab, "快捷键"))
        .when(tab == 0, |v| {
            v.child(dropdown(s, Picker::SourceLanguage(Page::Assistant)))
                .child(dropdown(s, Picker::TargetLanguage(Page::Assistant)))
        })
        .child(dropdown(s, Picker::Usage(task)))
        .when(tab == 2, |v| {
            #[cfg(windows)]
            let v = v.child(capabilities(s));
            v.child(dropdown(s, Picker::Reasoning).tooltip(line(
                "思考档位取决于所选模型，较高档位可能增加耗时和费用。",
                12.,
                theme().fg,
            )))
        });
    #[cfg(windows)]
    let body = body.child(when(
        move || shortcuts::assistant_label(s, tab).is_some(),
        move || shortcuts::assistant_access(s, tab),
    ));
    #[cfg(windows)]
    let body = body.when(tab == 2, |v| {
        v.child(
            crate::panels::pref(s, "自动折叠为桌面挂起气泡", |p| {
                &mut p.assistant.auto_fold
            })
            .tooltip(line(
                "移开焦点后自动收起为屏幕右侧气泡，后台继续思考。",
                12.,
                theme().fg,
            )),
        )
        .child(when(
            move || s.prefs.with(|p| p.voice().is_some()),
            move || {
                let t = theme();
                view()
                    .child(
                        toggle(
                            "回答完成后自动语音播报",
                            move || s.prefs.with(|p| p.auto_speak()),
                            move || {
                                s.prefs.update(|p| {
                                    p.assistant.auto_speak = if p.auto_speak() {
                                        None
                                    } else {
                                        p.service(Task::Ask).map(|v| v.id.clone())
                                    }
                                })
                            },
                        )
                        .tooltip(line(
                            "所选模型配套支持语音合成时，回答生成完毕自动朗读。",
                            12.,
                            t.fg,
                        )),
                    )
                    .child(line(
                        "朗读会将回答发送给配套的语音服务，可能收费。",
                        12.,
                        t.muted,
                    ))
            },
        ))
        .child(row(
            "历史记录",
            button("查看", false, move || {
                s.answer.with(|chat| chat.history_window(s))
            }),
        ))
    });
    if pro {
        body.child(manage(s, tab, false))
            .child(s.trials[tab].panel(s, tab))
    } else {
        body.child(picker_row(s, tab, None))
    }
}
