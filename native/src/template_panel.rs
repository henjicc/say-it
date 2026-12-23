use super::*;
use engine::Task;
use nsh_core::overlay::{Align, Placement};
use picker::{Picker, dropdown};
use templates::{AcpPermissionMode, LIMIT};

pub const VISION_NOTICE: (Page, usize) = (Page::Assistant, 5);
pub const ACP_BYPASS: (Page, usize) = (Page::Assistant, 6);

const BRAIN: &str = "M12 5a3 3 0 0 0-6 0 4 4 0 0 0-2 6 4 4 0 0 0 1 6 4 4 0 0 0 7 2V5a3 3 0 0 1 6 0 4 4 0 0 1 2 6 4 4 0 0 1-1 6 4 4 0 0 1-7 2M6 5v2m12-2v2M8 13a4 4 0 0 0 4-4 4 4 0 0 0 4 4";
const GLOBE: &str = "M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20ZM2 12h20M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10Z";
const MONITOR: &str = "M2 4h20v12H2zM8 20h8M12 16v4";
const SPEAKER: &str = "M11 4 5 9H2v6h3l6 5zM15 9a4 4 0 0 1 0 6m3-9a8 8 0 0 1 0 12";
const FOLDER: &str = "M3 8V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z";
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
                    .tooltip(line("删除当前模板", 12., theme().fg))
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .px(px(0.))
                    .disabled(move || c() <= 1)
                    .child(glyph(
                        "M3 6H21M9 6V3H15V6M5 6L6 21H18L19 6M10 10V17M14 10V17",
                        theme().muted,
                        14.,
                    ))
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
                return view().into_element();
            };
            let name = s.prefs.with(|p| {
                let c = &p.assistant.templates[tab];
                c.label(c.active)
            });
            let (title, detail, label, danger) = match op {
                Confirm::Delete => (
                    "删除模板",
                    s.prefs
                        .with(|p| p.assistant.templates[tab].delete_message()),
                    "确认删除",
                    true,
                ),
                Confirm::Reset => (
                    "恢复默认模板",
                    format!("将把“{name}”恢复为内置内容，当前改动会被覆盖。"),
                    "恢复默认",
                    false,
                ),
            };
            confirm_modal_overlay(
                title,
                &detail,
                label,
                danger,
                move || {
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
                },
                move || confirm.set(None),
            )
            .into_element()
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
                .when(!deleted.is_empty(), |v| {
                    v.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .pt(px(20.))
                            .pb(px(8.))
                            .child(glyph(
                                "M3 6H21M9 6V3H15V6M5 6L6 21H18L19 6M10 10V17M14 10V17",
                                theme().subtle,
                                13.,
                            ))
                            .child(line("模板回收站", 12., theme().muted)),
                    )
                })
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
            .focus_visible(move |v| v.outline(px(1.5)).outline_color(rgb(t.accent)))
            .label(hint.clone())
            .tooltip(line(hint, 12., t.fg))
            .transition_colors()
            .duration(duration(FAST))
            .bg(rgb(if active { t.soft } else { t.well }))
            .when(!active, |v| v.opacity(0.55))
            .child(glyph(path, if active { t.accent } else { t.subtle }, 14.))
    };
    view().child(dynamic(move || {
        let Some(caps) = s.prefs.with(|p| p.ask_capabilities()) else {
            return view();
        };
        if !(caps.reasoning || caps.web_search || caps.vision || caps.tts) {
            return view();
        }
        let (level, web_on, vision_on) = s.prefs.with(|p| {
            (
                p.assistant.reasoning,
                p.assistant.web_search_enabled,
                p.active_ask_vision_authorized(),
            )
        });
        let row_hint = if caps.is_deepseek {
            let model = if caps.model_name.is_empty() {
                "默认模型".to_owned()
            } else {
                caps.model_name.clone()
            };
            format!("当前使用 DeepSeek（{model}），已按能力自动接入配套服务")
        } else {
            "按所选大模型自动启用配套能力；推荐 DeepSeek 获得完整体验".to_owned()
        };
        let mut icons = view().flex_row().gap(px(6.));
        if caps.reasoning {
            icons = icons.child(badge(
                BRAIN,
                level != services::Thinking::Off,
                format!("深度思考：{}", level.label()),
            ));
        }
        if caps.web_search {
            icons = icons.child(badge(
                GLOBE,
                web_on,
                if web_on {
                    "联网与读网页：已自动启用"
                } else {
                    "联网与读网页：已手动关闭"
                }
                .into(),
            ));
        }
        if caps.vision {
            icons = icons.child(badge(
                MONITOR,
                vision_on,
                if vision_on {
                    "视觉看屏：已为当前模型授权启用"
                } else {
                    "视觉看屏：未开启或待授权"
                }
                .into(),
            ));
        }
        if caps.tts {
            icons = icons.child(badge(
                SPEAKER,
                true,
                "语音播报：已自动启用（回答卡片可一键朗读）".into(),
            ));
        }
        row("自动启用能力", icons).tooltip(line(row_hint, 12., t.fg))
    }))
}

fn acp_controls(s: Studio, pro: bool) -> View {
    let t = theme();
    let menu_open = signal(false);
    let anchor = element_ref();
    let draft = signal(s.prefs.with_untracked(|p| p.assistant.acp_workspace_dir.clone()));
    effect(move || {
        let saved = s.prefs.with(|p| p.assistant.acp_workspace_dir.clone());
        if draft.get_untracked() != saved {
            draft.set(saved);
        }
    });
    let commit_workspace = move || {
        let trimmed: String = draft.get_untracked().trim().chars().take(1024).collect();
        draft.set(trimmed.clone());
        if s.prefs.with_untracked(|p| p.assistant.acp_workspace_dir != trimmed) {
            s.prefs
                .update(|p| p.assistant.acp_workspace_dir = trimmed.clone());
        }
    };
    let close_menu = move || menu_open.set(false);
    let perm_row = row(
        "执行权限",
        view()
            .child(
                action("执行权限", move || menu_open.update(|v| *v = !*v))
                    .element_ref(&anchor)
                    .px(px(6.))
                    .mr(px(-6.))
                    .gap(px(6.))
                    .hover(move |v| v.bg(rgb(t.surface)))
                    .child(dynamic(move || {
                        line(
                            s.prefs.with(|p| p.assistant.acp_permission_mode.label()),
                            13.,
                            t.muted,
                        )
                    }))
                    .child(glyph(DOWN, t.muted, 14.)),
            )
            .child(dynamic(move || {
                if !menu_open.get() || outgoing() {
                    return view().into_element();
                }
                let current = s.prefs.with(|p| p.assistant.acp_permission_mode);
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .align(Align::End)
                    .offset(px(4.))
                    .margin(px(8.))
                    .w(px(176.))
                    .on_press_outside(move |_: &Point<Points>| close_menu())
                    .on_cancel(move || {
                        close_menu();
                        anchor.focus();
                    })
                    .child(slide(
                        view()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(rgb(t.overlay))
                            .shadow(menu_shadow())
                            .p(px(4.))
                            .children(AcpPermissionMode::ALL.into_iter().map(move |mode| {
                                let selected = current == mode;
                                action(mode.label(), move || {
                                    close_menu();
                                    if mode == AcpPermissionMode::Bypass
                                        && s.prefs.with_untracked(|p| {
                                            p.assistant.acp_permission_mode
                                                != AcpPermissionMode::Bypass
                                        })
                                    {
                                        s.modal.set(Some(ACP_BYPASS));
                                        return;
                                    }
                                    s.prefs.update(|p| p.assistant.acp_permission_mode = mode);
                                })
                                .h(px(30.))
                                .px(px(8.))
                                .justify_between()
                                .when(selected, |v| v.bg(rgb(t.soft)))
                                .child(line(
                                    mode.label(),
                                    13.,
                                    if selected { t.accent } else { t.fg },
                                ))
                                .when(selected, |v| v.child(glyph(CHECK, t.accent, 14.)))
                            })),
                        -4.,
                        true,
                        140.,
                    ))
                    .into_element()
            })),
    );
    let perm_row = if pro {
        perm_row.tooltip(line(
            "控制 Agent 在问答中可调用的工具范围；听写润色、选区编辑与翻译输入始终禁用工具。",
            12.,
            t.fg,
        ))
    } else {
        perm_row
    };

    let ws_row = move || {
        let r = row(
            "工作目录",
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .w(px(256.))
                .max_w(relative(0.68))
                .child(
                    editor(
                        "工作目录",
                        "默认空沙箱",
                        30.,
                        move || draft.get(),
                        move |v| draft.set(v.to_owned()),
                    )
                    .max_length(1024u32)
                    .on_blur(commit_workspace)
                    .on_submit(move |_: &str| commit_workspace())
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.5)),
                )
                .child(
                    action("选择", move || {
                        if s.preview {
                            return;
                        }
                        spawn(async move {
                            let dialog = nsh_core::file_dialog::OpenDialog::folders();
                            match pick_paths(dialog).await {
                                Ok(Some(paths)) => {
                                    if let Some(first) = paths.into_iter().next() {
                                        let chosen: String = first
                                            .to_string_lossy()
                                            .trim()
                                            .chars()
                                            .take(1024)
                                            .collect();
                                        if !chosen.is_empty() {
                                            draft.try_set(chosen.clone());
                                            s.prefs.update(|p| {
                                                p.assistant.acp_workspace_dir = chosen
                                            });
                                        }
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => s.message.set(format!("选择目录失败：{e}")),
                            }
                        });
                    })
                    .h(px(28.))
                    .px(px(6.))
                    .gap(px(4.))
                    .flex_none()
                    .child(glyph(FOLDER, t.muted, 13.))
                    .child(line("选择", 12., t.muted)),
                )
                .child(when(
                    move || !draft.with(|v| v.trim().is_empty()),
                    move || {
                        button("清空", false, move || {
                            draft.set(String::new());
                            s.prefs
                                .update(|p| p.assistant.acp_workspace_dir.clear())
                        })
                        .h(px(28.))
                        .flex_none()
                    },
                )),
        );
        if pro {
            r.tooltip(line(
                "Agent 仅在此目录内读写或执行命令；留空则自动使用内置隔离空沙箱。",
                12.,
                t.fg,
            ))
        } else {
            r
        }
    };

    view()
        .child(perm_row)
        .child(when(
            move || {
                s.prefs
                    .with(|p| p.assistant.acp_permission_mode != AcpPermissionMode::NoTools)
            },
            move || slide(ws_row(), -4., true, 160.),
        ))
}

pub fn acp_bypass_dialog(s: Studio) -> View {
    let t = theme();
    view()
        .gap(px(16.))
        .child(line(
            "开启后，Agent 在智能助手问答中执行文件修改、终端命令或其他操作时将跳过所有确认提示。建议仅在受信任的工作目录中使用，或改用「保守」/「自动批准」模式。",
            13.,
            t.muted,
        ))
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(secondary("取消", move || s.modal.set(None)))
                .child(
                    action("确认开启 Bypass", move || {
                        s.modal.set(None);
                        s.prefs.update(|p| {
                            p.assistant.acp_permission_mode = AcpPermissionMode::Bypass
                        });
                    })
                    .h(px(28.))
                    .bg(rgb(RED))
                    .hover(move |v| v.bg(rgb(blend(RED, 0, 10))))
                    .child(
                        line("确认开启 Bypass", 12.5, 0xffffff)
                            .font_weight(FontWeight::MEDIUM),
                    ),
                ),
        )
}

pub fn vision_notice_dialog(s: Studio) -> View {
    let t = theme();
    let dont_remind = signal(false);
    let pending = s.pending_vision_switch.get_untracked();
    let is_switch = pending.is_some();
    let model_label = pending
        .as_ref()
        .map(|(_, _, label)| label.clone())
        .unwrap_or_else(|| {
            s.prefs.with_untracked(|p| {
                p.ask_capabilities()
                    .map(|c| c.display_label)
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| "在线视觉模型".into())
            })
        });
    let main = if is_switch {
        format!(
            "当前已开启「提问时允许看屏截图」。切换为支持视觉的 {model_label} 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。"
        )
    } else {
        format!(
            "当前智能助手使用的是支持视觉的在线模型 {model_label}。开启后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。"
        )
    };
    let sub = if is_switch {
        "本机已自动跳过密码框、失焦切换窗口与黑名单软件；如不希望发送截图，可选择下方「切换并关闭截图」。"
    } else {
        "本机已自动跳过密码框、失焦切换窗口与黑名单软件，可随时关闭。"
    };
    let close = move || {
        s.pending_vision_switch.set(None);
        s.modal.set(None);
    };
    let pending_disable = pending.clone();
    let pending_confirm = pending;
    view()
        .gap(px(14.))
        .child(line(main, 13.5, t.fg))
        .child(line(sub, 12., t.subtle))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .pt(px(8.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            checkbox(
                                "不再提醒",
                                move || dont_remind.get(),
                                move || dont_remind.update(|v| *v = !*v),
                            )
                            .ml(px(-9.)),
                        )
                        .child(
                            view()
                                .cursor_pointer()
                                .on_press(move || dont_remind.update(|v| *v = !*v))
                                .child(line("不再提醒", 12., t.muted)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(secondary("取消", close))
                        .when_some(pending_disable, |v, (key, route_val, _)| {
                            v.child(secondary("切换并关闭截图", move || {
                                let key = key.clone();
                                let route_val = route_val.clone();
                                s.update_models(|p| {
                                    p.selection.routes.insert(key, route_val);
                                    p.assistant.screen_vision_enabled = false;
                                    p.session_vision_consent = None;
                                });
                                close();
                            }))
                        })
                        .child(button(
                            if is_switch { "确认切换" } else { "确认开启" },
                            true,
                            move || {
                                let remember = dont_remind.get_untracked();
                                if let Some((key, route_val, _)) = pending_confirm.clone() {
                                    s.update_models(|p| {
                                        p.selection.routes.insert(key, route_val);
                                        if let Some(svc) = p.service(Task::Ask).cloned() {
                                            p.grant_vision_consent(&svc, remember);
                                            p.assistant.screen_vision_enabled = true;
                                        }
                                    });
                                } else {
                                    s.prefs.update(|p| {
                                        if let Some(svc) = p.service(Task::Ask).cloned() {
                                            p.grant_vision_consent(&svc, remember);
                                            p.assistant.screen_vision_enabled = true;
                                        }
                                    });
                                }
                                close();
                            },
                        )),
                ),
        )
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
            v.child(capabilities(s))
                .child(when(
                    move || {
                        s.prefs
                            .with(|p| p.ask_capabilities().is_none_or(|c| c.reasoning))
                    },
                    move || {
                        let d = dropdown(s, Picker::Reasoning);
                        if pro {
                            d.tooltip(line(
                                "与 SDK 思考档位一致，各模型会自动映射到最接近的支持档位；关则最快直接回复。",
                                12.,
                                theme().fg,
                            ))
                        } else {
                            d
                        }
                    },
                ))
                .child(when(
                    move || {
                        s.prefs
                            .with(|p| p.ask_capabilities().is_some_and(|c| c.is_acp))
                    },
                    move || acp_controls(s, pro),
                ))
        });
    let body = body.when(tab == 2, |v| {
        let v = v.child({
            let row_view = crate::panels::pref(s, "自动折叠为桌面挂起气泡", |p| {
                &mut p.assistant.auto_fold
            });
            if pro {
                row_view.tooltip(line(
                    "移开焦点后自动收起为屏幕右侧气泡，后台继续思考与检索。",
                    12.,
                    theme().fg,
                ))
            } else {
                row_view
            }
        });
        let v = v
            .child(when(
                move || {
                    s.prefs
                        .with(|p| p.ask_capabilities().is_none_or(|c| c.web_search))
                },
                move || {
                    let row_view = crate::panels::pref(s, "默认联网与读网页", |p| {
                        &mut p.assistant.web_search_enabled
                    });
                    if pro {
                        row_view.tooltip(line(
                            "提问时自动联网检索并读取附带链接正文；翻译与选区编辑不受影响。",
                            12.,
                            theme().fg,
                        ))
                    } else {
                        row_view
                    }
                },
            ))
            .child(when(
                move || {
                    s.prefs
                        .with(|p| p.ask_capabilities().is_none_or(|c| c.vision))
                },
                move || {
                    let row_view = toggle(
                        "提问时允许看屏截图",
                        move || s.prefs.with(|p| p.active_ask_vision_authorized()),
                        move || {
                            let (authorized, consented, supports_vision) =
                                s.prefs.with_untracked(|p| {
                                    let svc = p.service(Task::Ask);
                                    (
                                        p.active_ask_vision_authorized(),
                                        svc.is_some_and(|svc| p.has_vision_consent_for(svc)),
                                        svc.is_some_and(|svc| p.ask_capabilities_for(svc).vision),
                                    )
                                });
                            if authorized {
                                s.prefs.update(|p| {
                                    p.assistant.screen_vision_enabled = false;
                                    p.session_vision_consent = None;
                                });
                            } else if supports_vision && !consented {
                                s.pending_vision_switch.set(None);
                                s.modal.set(Some(VISION_NOTICE));
                            } else if supports_vision {
                                s.prefs
                                    .update(|p| p.assistant.screen_vision_enabled = true);
                            } else {
                                s.message.set("请先在「模型与服务」配置支持看屏视觉的问答模型".into());
                            }
                        },
                    );
                    if pro {
                        row_view.tooltip(line(
                            "捕获前台窗口画面辅助理解；自动避开密码框与隐私黑名单应用。",
                            12.,
                            theme().fg,
                        ))
                    } else {
                        row_view
                    }
                },
            ));
        let v = v
            .child(when(
                move || s.prefs.with(|p| p.voice().is_some()),
                move || {
                    let t = theme();
                    let row_view = toggle(
                        "回答完成后自动语音播报",
                        move || s.prefs.with(|p| p.auto_speak()),
                        move || {
                            s.prefs.update(|p| {
                                let next = !p.auto_speak();
                                p.assistant.auto_speak_enabled = next;
                                p.assistant.auto_speak =
                                    next.then(|| p.service(Task::Ask).map(|v| v.id.clone())).flatten();
                            })
                        },
                    );
                    view().child(if pro {
                        row_view.tooltip(line(
                            "所选模型配套支持语音合成时，回答生成完毕自动朗读。",
                            12.,
                            t.fg,
                        ))
                    } else {
                        row_view
                    })
                },
            ))
            .child(row(
                "历史记录",
                button("查看", false, move || {
                    #[cfg(windows)]
                    s.answer.with(|chat| chat.history_window(s));
                    #[cfg(not(windows))]
                    {
                        let _ = s.try_go(Page::History);
                    }
                }),
            ));
        v
    });
    if pro {
        body.child(manage(s, tab, false))
            .child(s.trials[tab].panel(s, tab))
    } else {
        body.child(picker_row(s, tab, None))
    }
}
