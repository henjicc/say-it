use crate::{
    application::{LANGUAGES, Layout, Page, Preferences},
    engine::{self, Model, Source, Task},
    state::{Activity, Studio},
    widgets::*,
};
use nsh_core::{file_dialog::OpenDialog, prelude::*};

pub fn tabs(page: Page) -> &'static [&'static str] {
    match page {
        Page::Dictation => &["按键听写", "智能润色", "悬浮球"],
        Page::Captions => &["基础", "字幕样式", "过滤词"],
        Page::Transcript => &["音视频文件", "会议录音"],
        Page::Assistant => &["智能润色", "翻译输入", "会议纪要"],
        Page::Models => &["本地模型"],
        Page::Lexicon => &["热词与上下文", "本地规则"],
        Page::History => &["本次运行"],
        Page::Settings => &["基础", "麦克风", "关于"],
    }
}

fn pref(s: Studio, name: &'static str, key: fn(&mut Preferences) -> &mut bool) -> View {
    toggle(
        name,
        move || *key(&mut s.prefs.get()),
        move || {
            s.prefs.update(|p| {
                let v = key(p);
                *v = !*v;
            })
        },
    )
}

fn select(
    s: Studio,
    name: &str,
    options: &[&str],
    key: fn(&mut Preferences) -> &mut usize,
) -> View {
    row(
        name,
        dynamic({
            let names = options.iter().map(|x| x.to_string()).collect::<Vec<_>>();
            move || {
                segments(
                    &names.iter().map(String::as_str).collect::<Vec<_>>(),
                    *key(&mut s.prefs.get()),
                    move |i| s.prefs.update(|p| *key(p) = i),
                )
            }
        }),
    )
}

fn setting(
    s: Studio,
    label: &str,
    hint: &str,
    height: f32,
    key: fn(&mut Preferences) -> &mut String,
) -> Input {
    editor(
        label,
        hint,
        height,
        move || key(&mut s.prefs.get()).clone(),
        move |value| s.prefs.update(|p| *key(p) = value.into()),
    )
}

fn microphone(s: Studio) -> View {
    let t = theme();
    view()
        .flex_col()
        .child(row(
            "麦克风",
            button("选择设备", false, move || match engine::microphones() {
                Ok(devices) => {
                    s.devices.set(devices);
                    s.panel.update(|p| *p = !*p);
                }
                Err(e) => s.message.set(e),
            }),
        ))
        .child(dynamic(move || {
            let name = s.prefs.with(|p| p.mic.clone());
            line(
                if name.is_empty() {
                    "系统默认".into()
                } else {
                    name
                },
                12.,
                t.muted,
            )
            .truncate()
        }))
        .child(when(
            move || s.panel.get(),
            move || {
                let devices = s.devices.get();
                view()
                    .flex_col()
                    .items_start()
                    .child(button("系统默认", false, move || {
                        s.prefs.update(|p| p.mic.clear());
                        s.panel.set(false)
                    }))
                    .children(devices.into_iter().map(move |name| {
                        let device = name.clone();
                        action(&name, move || {
                            s.prefs.update(|p| p.mic = device.clone());
                            s.panel.set(false)
                        })
                        .child(line(name, 13., t.fg).truncate())
                    }))
            },
        ))
}

fn rules(s: Studio) -> View {
    view()
        .flex_col()
        .gap(px(8.))
        .child(pref(s, "本地规则", |p| &mut p.rules))
        .child(when(
            move || s.prefs.with(|p| p.rules),
            move || {
                view()
                    .flex_col()
                    .gap(px(8.))
                    .child(setting(
                        s,
                        "查找替换",
                        "每行一条　查找 → 替换\n正则:表达式 → 替换",
                        150.,
                        |p| &mut p.substitutions,
                    ))
                    .child(button("在听写文本上应用", false, move || {
                        match s
                            .prefs
                            .get_untracked()
                            .process(&s.draft.text.get_untracked())
                        {
                            Ok(text) => {
                                s.draft.replace(text);
                                s.go(Page::Dictation)
                            }
                            Err(e) => s.message.set(e),
                        }
                    }))
            },
        ))
}

fn ai(s: Studio) -> View {
    view()
        .flex_col()
        .child(pref(s, "听写后智能润色", |p| &mut p.polish))
        .child(when(
            move || s.prefs.with(|p| p.polish),
            move || {
                view()
                    .flex_col()
                    .child(model_row(s, true))
                    .child(intensity(s))
            },
        ))
        .child(pref(s, "中文数字转写", |p| &mut p.digits))
        .child(group("文本处理"))
        .child(rules(s))
}

fn model_row(s: Studio, llm: bool) -> View {
    row(
        if llm { "整理模型" } else { "识别模型" },
        dynamic(move || {
            let (asr, polish) = s.available.get();
            let name = match (llm, asr, polish) {
                (true, _, Model::Legacy | Model::Current) => "SayIt Polish 4B",
                (false, true, _) => "Paraformer Online",
                _ => "选择模型目录",
            };
            button(name, false, move || s.go(Page::Models))
        }),
    )
}

fn intensity(s: Studio) -> View {
    select(s, "润色程度", &["标准", "轻度", "深度"], |p| {
        &mut p.level
    })
}

fn models(s: Studio) -> View {
    let t = theme();
    view()
        .flex_col()
        .gap(px(8.))
        .child(dynamic(move || {
            let (asr, llm) = s.available.get();
            let mark = |ok| {
                if ok {
                    line("已就绪", 13., t.accent)
                } else {
                    line("缺少文件", 13., RED)
                }
            };
            view()
                .flex_col()
                .child(row("Paraformer Online · 中英双语", mark(asr)))
                .child(row(
                    "SayIt Polish · 4B",
                    match llm {
                        Model::Legacy => line("旧版 · 仅润色", 13., t.muted),
                        Model::Current => mark(true),
                        Model::Missing => mark(false),
                    },
                ))
        }))
        .child(group("模型文件"))
        .child(dynamic(move || {
            if s.preview {
                return line("本地模型目录", 12., t.muted);
            }
            let dir = engine::asr_dir(&s.prefs.get());
            line(
                dir.parent().unwrap_or(&dir).display().to_string(),
                12.,
                t.muted,
            )
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .child(button("选择目录", true, move || {
                    spawn(async move {
                        match pick_paths(OpenDialog::folders()).await {
                            Ok(Some(paths)) => {
                                if let Some(dir) = paths.first() {
                                    s.prefs
                                        .update(|p| p.models = dir.to_string_lossy().into_owned())
                                }
                            }
                            Ok(None) => {}
                            Err(e) => s.message.set(e),
                        }
                    });
                }))
                .child(button("恢复默认", false, move || {
                    s.prefs.update(|p| p.models.clear())
                })),
        )
        .child(line(
            "目录下读取 paraformer-online 与 polish-4b。翻译和纪要需要 SayIt Polish v2.2。",
            12.,
            t.muted,
        ))
}

fn history(s: Studio) -> View {
    let t = theme();
    let search = signal(String::new());
    view()
        .flex_col()
        .gap(px(8.))
        .child(editor(
            "搜索历史",
            "搜索本次运行的记录",
            38.,
            move || search.get(),
            move |v| search.set(v.to_owned()),
        ))
        .child(dynamic(move || {
            let query = search.get();
            let records = s.history.with(|items| {
                items
                    .iter()
                    .filter(|(_, v)| v.contains(&query))
                    .cloned()
                    .collect::<Vec<_>>()
            });
            view()
                .flex_col()
                .when(records.is_empty(), |v| {
                    v.child(line("暂无记录", 13., t.muted))
                })
                .children(records.into_iter().map(|(page, value)| {
                    let data = value.clone();
                    let original = value.clone();
                    view()
                        .flex_col()
                        .gap(px(4.))
                        .py(px(8.))
                        .child(row(
                            page.name(),
                            view()
                                .flex_row()
                                .child(button("交给助手", false, move || {
                                    s.assistant_input(original.clone())
                                }))
                                .child(button("复制", false, move || s.copy(data.clone()))),
                        ))
                        .child(line(value.chars().take(240).collect::<String>(), 14., t.fg))
                }))
        }))
}

fn export(s: Studio, page: Page) -> View {
    view()
        .flex_col()
        .child(group("导出"))
        .child(
            view()
                .flex_row()
                .child(button("纯文本", false, move || s.export(page, false)))
                .child(button("字幕 SRT", false, move || s.export(page, true))),
        )
        .child(line("字幕时间按识别分段估算。", 12., theme().muted))
}

pub fn controls(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    let body = view().flex_col();
    match (page, tab) {
        (Page::Dictation, 0) => body
            .child(model_row(s, false))
            .child(microphone(s))
            .child(group("语音处理"))
            .child(pref(s, "智能润色", |p| &mut p.polish))
            .child(pref(s, "本地规则", |p| &mut p.rules))
            .child(row(
                "热词与上下文",
                button("编辑词库", false, move || s.go(Page::Lexicon)),
            ))
            .child(group("快捷键"))
            .child(toggle(
                if cfg!(target_os = "macos") {
                    "全局听写　⌘ ⇧ D"
                } else {
                    "全局听写　Ctrl + Shift + D"
                },
                move || s.global_key.get(),
                move || s.global_key.update(|v| *v = !*v),
            ))
            .child(line("仅本次运行有效，结果保留在试说区。", 12., t.muted)),
        (Page::Dictation, 1) => ai(s),
        (Page::Dictation, _) => body.child(toggle(
            "常驻桌面悬浮球",
            move || s.orb.get(),
            move || s.orb.update(|x| *x = !*x),
        )),
        (Page::Captions, 0) => body
            .child(model_row(s, false))
            .child(microphone(s))
            .child(toggle(
                "独立字幕窗",
                move || s.floating.get(),
                move || s.floating.update(|x| *x = !*x),
            ))
            .child(export(s, page)),
        (Page::Captions, 2) => body
            .child(pref(s, "遮蔽敏感词", |p| &mut p.filter_captions))
            .child(setting(
                s,
                "过滤词",
                "每行一个词，匹配后显示为星号",
                145.,
                |p| &mut p.filtered_words,
            ))
            .child(line("下次开始字幕时生效。", 12., t.muted)),
        (Page::Captions, _) => body
            .child(select(
                s,
                "字幕大小",
                &["标准", "大", "特大"],
                |p| &mut p.caption_size,
            ))
            .child(toggle(
                "独立字幕窗",
                move || s.floating.get(),
                move || s.floating.update(|x| *x = !*x),
            )),
        (Page::Transcript, _) => body
            .child(model_row(s, false))
            .when(tab == 1, |v| v.child(microphone(s)))
            .child(export(s, page))
            .child(group("整理"))
            .child(dynamic(move || {
                if s.available.get().1 == Model::Current {
                    button("生成会议纪要", false, move || {
                        s.transform(Task::Summary, s.transcript.text)
                    })
                } else {
                    button("纪要需要 v2.2 模型", false, move || {
                        s.go(Page::Models)
                    })
                }
            })),
        (Page::Assistant, _) => body
            .child(model_row(s, true))
            .when(tab == 0, |v| v.child(intensity(s)))
            .when(tab == 1, |v| {
                v.child(select(s, "翻译成", &LANGUAGES, |p| &mut p.language))
            })
            .when(tab == 2, |v| {
                v.child(select(
                    s,
                    "输出格式",
                    &["纪要", "简报", "待办"],
                    |p| &mut p.summary_style,
                ))
            })
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(group("原文"))
                    .child(when(
                        move || s.assistant.has_previous(),
                        move || button("切换草稿", false, move || s.assistant.swap()),
                    )),
            )
            .child(editor(
                "助手输入",
                "输入或粘贴文本",
                170.,
                move || s.assistant.text.get(),
                move |v| s.assistant.text.set(v.into()),
            )),
        (Page::Models, _) => models(s),
        (Page::Lexicon, 0) => body
            .gap(px(8.))
            .child(group("热词"))
            .child(setting(
                s,
                "热词",
                "每行一个词，用于本地润色与纪要",
                166.,
                |p| &mut p.vocabulary,
            ))
            .child(group("润色上下文"))
            .child(setting(
                s,
                "上下文",
                "提供术语、场景或书写习惯",
                120.,
                |p| &mut p.context,
            )),
        (Page::Lexicon, _) => rules(s),
        (Page::History, _) => history(s),
        (Page::Settings, 0) => body
            .child(group("窗口"))
            .child(mode_switch(s))
            .child(select(s, "外观", &["系统", "浅色", "深色"], |p| {
                &mut p.theme
            }))
            .child(group("本机"))
            .child(pref(s, "本次运行保留历史", |p| &mut p.history))
            .child(row(
                "模型与设备",
                button("本地模型", false, move || s.go(Page::Models)),
            ))
            .child(row(
                "个人词库",
                button("管理", false, move || s.go(Page::Lexicon)),
            )),
        (Page::Settings, 1) => microphone(s),
        (Page::Settings, _) => body
            .gap(px(12.))
            .child(heading("说吧！测试版"))
            .child(line("Native Shell  ·  Rust", 13., t.muted))
            .child(line(
                "仅使用本地模型。偏好独立保存，退出测试版后清空本次历史。",
                13.,
                t.muted,
            )),
    }
}

pub fn mode_switch(s: Studio) -> View {
    view()
        .child(row(
            "窗口模式",
            dynamic(move || {
                let pro = s.prefs.with(|p| p.pro);
                segments(&["简易", "专业"], pro as usize, move |i| {
                    s.prefs.update(|p| p.pro = i == 1);
                })
            }),
        ))
        .child(when(
            move || s.prefs.with(|p| p.pro) && s.layout.get() != Layout::Pro,
            move || line("加宽至 800 后恢复专业模式", 12., theme().muted),
        ))
}

pub fn primary(s: Studio, page: Page, tab: usize) -> AnyElement {
    dynamic(move || {
        if let Some((owner, activity)) = s.busy.get() {
            let label = match activity {
                Activity::Processing => "取消处理",
                Activity::Mic => "结束录音",
                Activity::File => "取消转写",
            };
            return view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .when(owner != page, |v| {
                    v.child(button(owner.name(), false, move || s.go(owner)))
                })
                .child(
                    action(label, move || s.stop())
                        .bg(rgb(RED))
                        .child(line(label, 13., 0xffffff)),
                );
        }
        if page == Page::Assistant && tab != 0 && s.available.get().1 != Model::Current {
            return view().child(button("选择 v2.2 模型以继续", false, move || {
                s.go(Page::Models)
            }));
        }
        let label = match page {
            Page::Transcript if tab == 0 => "选择音视频文件",
            Page::Assistant => ["开始润色", "开始翻译", "生成纪要"][tab],
            Page::Dictation => "开始听写",
            Page::Captions => "开始字幕",
            _ => "开始录音",
        };
        view()
            .flex_row()
            .items_center()
            .child(button(label, true, move || match page {
                Page::Transcript if tab == 0 => s.file(),
                Page::Assistant => s.transform(
                    [Task::Polish, Task::Translate, Task::Summary][tab],
                    s.assistant.text,
                ),
                _ => s.start(page, Source::Microphone),
            }))
    })
}
