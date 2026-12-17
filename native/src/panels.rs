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
        Page::Captions => &["生成字幕", "实时字幕", "字幕编辑"],
        Page::Transcript => &["上传文件", "实时录音"],
        Page::Assistant => &["智能润色", "翻译输入", "会议纪要"],
        Page::Models => &["模型与目录"],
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
    let width = options.iter().map(|v| v.chars().count()).max().unwrap_or(2) as f32 * 13. + 21.;
    row(
        name,
        segments(
            options,
            move || *key(&mut s.prefs.get()),
            move |i| s.prefs.update(|p| *key(p) = i),
        )
        .w(px(width * options.len() as f32 + 4.)),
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
        hint.to_owned(),
        height,
        move || key(&mut s.prefs.get()).clone(),
        move |value| s.prefs.update(|p| *key(p) = value.into()),
    )
}

fn microphone(s: Studio) -> View {
    crate::picker::dropdown(
        s,
        "麦克风",
        move || s.prefs.with(|p| p.mic.clone()),
        move || {
            #[cfg(windows)]
            if s.preview {
                return Ok(crate::screenshot::devices());
            }
            let mut items = engine::microphones()?;
            items.insert(0, String::new());
            Ok(items)
        },
        move |name| s.prefs.update(|p| p.mic = name),
    )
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
                    .child(
                        button("在听写文本上应用", false, move || {
                            match s
                                .prefs
                                .get_untracked()
                                .process(&s.draft.text.get_untracked())
                            {
                                Ok(text) => {
                                    s.draft.text.set(text);
                                    s.go(Page::Dictation);
                                    s.trying.set(true)
                                }
                                Err(e) => s.message.set(e),
                            }
                        })
                        .disabled(move || {
                            s.draft.text.with(String::is_empty) || s.busy.get().is_some()
                        }),
                    )
            },
        ))
}

fn ai(s: Studio) -> View {
    view()
        .flex_col()
        .child(pref(s, "启用智能润色", |p| &mut p.polish))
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
        .child(group("个性化与规则"))
        .child(row(
            "个性设定",
            value("常用词与背景", NEXT, move || {
                s.modal.set(Some((Page::Lexicon, 0)))
            }),
        ))
        .child(row(
            "本地规则",
            dynamic(move || {
                value(
                    if s.prefs.with(|p| p.rules) {
                        "已开启"
                    } else {
                        "已关闭"
                    },
                    NEXT,
                    move || s.modal.set(Some((Page::Lexicon, 1))),
                )
            }),
        ))
}

fn model_row(s: Studio, llm: bool) -> View {
    row(
        if llm { "润色模型" } else { "识别模型" },
        dynamic(move || {
            let (asr, polish) = s.available.get();
            let name = match (llm, asr, polish) {
                (true, _, Model::Legacy | Model::Current) => "SayIt Polish 4B",
                (false, true, _) => "Paraformer Online",
                _ => "选择模型目录",
            };
            value(name, NEXT, move || s.go(Page::Models))
        }),
    )
}

fn intensity(s: Studio) -> View {
    select(s, "整理程度", &["标准", "轻度", "深度"], |p| {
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
                    line("已就绪", 12.5, t.success)
                } else {
                    line("缺少文件", 12.5, RED)
                }
            };
            view()
                .flex_col()
                .child(group("语音识别"))
                .child(row("Paraformer Online · 中英双语", mark(asr)))
                .child(group("文本处理"))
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
                    v.child(
                        view()
                            .items_center()
                            .gap(px(12.))
                            .py(px(68.))
                            .child(icon(Page::History, t.track, 34.))
                            .child(line(
                                if !query.is_empty() {
                                    "没有匹配的记录"
                                } else if s.prefs.with(|p| p.history) {
                                    "本次运行暂无记录"
                                } else {
                                    "已关闭历史记录"
                                },
                                13.,
                                t.muted,
                            )),
                    )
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
                                .child(copy_button(move || data.clone(), s.message)),
                        ))
                        .child(line(value, 14., t.fg).number_of_lines(5u32))
                }))
        }))
}

fn filters(s: Studio) -> View {
    let t = theme();
    view()
        .child(pref(s, "遮蔽敏感词", |p| &mut p.filter_captions))
        .child(when(
            move || s.prefs.with(|p| p.filter_captions),
            move || {
                view()
                    .gap(px(8.))
                    .pt(px(6.))
                    .child(setting(
                        s,
                        "过滤词",
                        "每行一个词，匹配后显示为星号",
                        145.,
                        |p| &mut p.filtered_words,
                    ))
                    .child(line("下次开始字幕时生效。", 12., t.muted))
            },
        ))
}

fn dropzone(s: Studio, page: Page) -> View {
    let t = theme();
    let path = s.media(page);
    let hover = signal(false);
    let pick = move || s.file(page);
    view()
        .on_file_drag_enter(move |_: &FileDragEvent| hover.set(true))
        .on_file_drag_leave(move || hover.set(false))
        .on_file_drop(move |e: &FileDropEvent| {
            hover.set(false);
            if let Some(file) = e
                .uris
                .first()
                .and_then(|url| nsh_core::access::file_url_path(url))
            {
                path.set(Some(file))
            } else {
                s.message.set("无法读取拖入的文件".into())
            }
        })
        .child(dynamic(move || {
            if let Some(file) = path.get() {
                return row(
                    &file.file_name().unwrap_or_default().to_string_lossy(),
                    button("更换", false, pick),
                );
            }
            let title = if page == Page::Transcript {
                "选择或拖入录音文件"
            } else {
                "选择或拖入音视频文件"
            };
            action(title, pick)
                .h(px(120.))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(move || -> AdaptiveColor {
                    rgb(if hover.get() { t.accent } else { t.edge }).into()
                })
                .flex_col()
                .gap(px(6.))
                .hover(move |v| v.bg(rgb(t.soft)).border_color(rgb(t.accent)))
                .child(glyph("M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5", t.subtle, 22.))
                .child(line(title, 13., t.fg).font_weight(FontWeight::MEDIUM))
                .when(page == Page::Transcript, |v| {
                    v.child(line("会议 · 电话 · 访谈 · MP3 / M4A / WAV", 12., t.subtle))
                })
        }))
}

pub fn controls(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    let body = view().flex_col();
    match (page, tab) {
        (Page::Dictation, 0) if s.layout.get_untracked() != Layout::Pro => body
            .child(row("快捷键", keycaps()))
            .child(
                toggle(
                    "全局听写",
                    move || s.global_key.get(),
                    move || s.global_key.update(|v| *v = !*v),
                )
                .tooltip(line("仅本次运行有效，结果保留在试说区", 12., t.fg)),
            )
            .child(model_row(s, false))
            .child(microphone(s)),
        (Page::Dictation, 0) => body
            .child(model_row(s, false))
            .child(microphone(s))
            .child(group("语音处理"))
            .child(pref(s, "智能润色", |p| &mut p.polish))
            .child(pref(s, "本地规则", |p| &mut p.rules))
            .child(row(
                "热词与上下文",
                value("编辑词库", NEXT, move || s.go(Page::Lexicon)),
            ))
            .child(group("快捷键"))
            .child(row("按键听写", keycaps()))
            .child(
                toggle(
                    "全局听写",
                    move || s.global_key.get(),
                    move || s.global_key.update(|v| *v = !*v),
                )
                .tooltip(line("仅本次运行有效，结果保留在试说区", 12., t.fg)),
            ),
        (Page::Dictation, 1) => ai(s),
        (Page::Dictation, _) => body.child(toggle(
            "常驻桌面悬浮球",
            move || s.orb.get(),
            move || s.orb.update(|x| *x = !*x),
        )),

        (Page::Captions, 0) | (Page::Transcript, 0) => body
            .child(dropzone(s, page))
            .child(group(if page == Page::Captions {
                "生成设置"
            } else {
                "转写设置"
            }))
            .child(model_row(s, false))
            .when(page == Page::Captions, |v| v.child(filters(s))),
        (Page::Captions, 1) => body
            .child(model_row(s, false))
            .child(microphone(s))
            .child(toggle(
                "独立字幕窗",
                move || s.floating.get(),
                move || s.floating.update(|x| *x = !*x),
            ))
            .child(group("字幕样式"))
            .child(select(
                s,
                "字幕大小",
                &["标准", "大", "特大"],
                |p| &mut p.caption_size,
            ))
            .child(filters(s)),
        (Page::Captions, _) => body
            .child(button("导入已有字幕文件", false, move || {
                s.import_captions()
            }))
            .child(group("批量调整"))
            .child(row(
                "本地规则",
                button("配置", false, move || {
                    s.modal.set(Some((Page::Lexicon, 1)))
                }),
            ))
            .child(
                button("应用本地规则", false, move || s.clean_captions()).disabled(move || {
                    s.busy.get().is_some()
                        || !s.prefs.with(|p| p.rules)
                        || s.captions.text.with(String::is_empty)
                }),
            ),
        (Page::Transcript, _) => body
            .child(group("实时会议录音"))
            .child(model_row(s, false))
            .child(microphone(s)),
        (Page::Assistant, _) => body
            .child(model_row(s, true))
            .when(tab == 0, |v| v.child(intensity(s)))
            .when(tab == 1, |v| {
                v.child(crate::picker::dropdown(
                    s,
                    "翻译成",
                    move || s.prefs.with(|p| LANGUAGES[p.language].into()),
                    || Ok(LANGUAGES.map(String::from).to_vec()),
                    move |value| {
                        if let Some(i) = LANGUAGES.iter().position(|&lang| lang == value) {
                            s.prefs.update(|p| p.language = i)
                        }
                    },
                ))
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
            .child(group("界面"))
            .child(mode_switch(s))
            .child(select(s, "外观", &["系统", "浅色", "深色"], |p| {
                &mut p.theme
            }))
            .child(group("本机"))
            .child(pref(s, "本次运行保留历史", |p| &mut p.history))
            .when(s.layout.get_untracked() == Layout::Single, |v| {
                v.child(row(
                    "模型与服务",
                    value("管理", NEXT, move || s.go(Page::Models)),
                ))
            }),
        (Page::Settings, 1) => microphone(s),
        (Page::Settings, _) => body
            .gap(px(12.))
            .pt(px(18.))
            .child(
                view()
                    .flex_row()
                    .gap(px(10.))
                    .items_center()
                    .child(icon(Page::Dictation, t.accent, 24.))
                    .child(heading("说吧！测试版"))
                    .child(line(
                        format!("v{}", env!("CARGO_PKG_VERSION")),
                        12.,
                        t.muted,
                    )),
            )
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
            "界面模式",
            segments(
                &["简易模式", "专业模式"],
                move || s.prefs.with(|p| p.pro as usize),
                move |i| s.prefs.update(|p| p.pro = i == 1),
            )
            .w(px(152.)),
        ))
        .child(when(
            move || s.prefs.with(|p| p.pro) && s.layout.get() != Layout::Pro,
            move || line("加宽至 800 后恢复专业模式", 12., theme().muted),
        ))
}

pub fn primary(s: Studio, page: Page, tab: usize) -> AnyElement {
    dynamic(move || {
        let pro = s.layout.get() == Layout::Pro;
        let height = if pro { 30. } else { 36. };
        if let Some((owner, activity)) = s.busy.get() {
            if owner != page {
                return view();
            }
            let label = match activity {
                Activity::Mic if owner == Page::Captions => "结束字幕",
                Activity::Mic if owner == Page::Dictation => "结束听写",
                Activity::Processing => "取消处理",
                Activity::Mic => "结束录音",
                Activity::File => "取消转写",
            };
            return action(label, move || s.stop())
                .h(px(height))
                .bg(rgb(RED))
                .hover(|v| v.bg(rgb(0xb83240)))
                .child(
                    view()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded(px(2.))
                        .bg(rgb(0xffffff)),
                )
                .child(line(label, 13., 0xffffff));
        }
        if page == Page::Assistant && tab != 0 && s.available.get().1 != Model::Current {
            return primary_face(action("选择 v2.2 模型以继续", move || {
                s.go(Page::Models)
            }))
            .h(px(height))
            .child(icon(Page::Models, 0xffffff, 16.))
            .child(line("选择 v2.2 模型以继续", 13., 0xffffff));
        }
        if page == Page::Captions && tab == 2 {
            return view();
        }
        let file = tab == 0 && matches!(page, Page::Captions | Page::Transcript);
        let label = match page {
            Page::Transcript if file => "开始转写",
            Page::Captions if file => "生成字幕",
            Page::Assistant => ["开始润色", "开始翻译", "生成纪要"][tab],
            Page::Dictation => "开始听写",
            Page::Captions => "开始字幕",
            _ => "开始录制会议",
        };
        let start = move || match page {
            _ if file => {
                if let Some(path) = s.media(page).get_untracked() {
                    s.start(page, Source::File(path))
                }
            }
            Page::Assistant => s.transform(
                [Task::Polish, Task::Translate, Task::Summary][tab],
                s.assistant.text,
            ),
            _ => s.start(page, Source::Microphone),
        };
        primary_face(action(label, start))
            .h(px(height))
            .disabled(move || {
                (file && s.media(page).with(Option::is_none))
                    || (page == Page::Assistant && s.assistant.text.with(|v| v.trim().is_empty()))
            })
            .gap(px(7.))
            .child(icon(
                if page == Page::Transcript && tab == 1 {
                    Page::Dictation
                } else {
                    page
                },
                0xffffff,
                16.,
            ))
            .child(line(label, 13.5, 0xffffff).font_weight(FontWeight::MEDIUM))
    })
}

pub fn readiness(s: Studio) -> View {
    let t = theme();
    let (asr, llm) = s.available.get();
    let ok = asr && (!s.prefs.with(|p| p.polish) || llm != Model::Missing);
    view()
        .h(px(24.))
        .flex_row()
        .gap(px(8.))
        .items_center()
        .child(view().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(if ok {
            t.success
        } else {
            0xd97706
        })))
        .child(line(
            if ok {
                "已就绪"
            } else {
                "缺少本地模型"
            },
            12.,
            t.subtle,
        ))
        .when(!ok, |v| {
            v.child(button("查看", false, move || s.go(Page::Models)))
        })
}

pub fn more(s: Studio) -> View {
    let t = theme();
    let card = move |i: usize, label: &str, description: &str, path: &str| {
        action(label, move || {
            s.tab.set(i);
            s.more.set(true)
        })
        .flex_1()
        .min_h(px(152.))
        .p(px(20.))
        .gap(px(0.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.surface))
        .flex_col()
        .items_start()
        .justify_start()
        .hover(move |v| v.border_color(rgb(t.edge)))
        .child(
            view()
                .w_full()
                .items_center()
                .flex_row()
                .justify_between()
                .child(
                    view()
                        .w(px(36.))
                        .h(px(36.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.soft_border))
                        .bg(rgb(t.soft))
                        .items_center()
                        .justify_center()
                        .child(glyph(path, t.accent, 18.)),
                )
                .child(glyph(NEXT, t.faint, 16.)),
        )
        .child(
            line(label, 14.5, t.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(16.)),
        )
        .child(line(description, 12.5, t.muted).mt(px(4.)))
    };
    view().flex_1().child(
        scroll().flex_1().child(
            view().items_center().p(px(32.)).child(
                view()
                    .w_full()
                    .max_w(px(820.))
                    .child(heading("更多功能"))
                    .child(
                        line(
                            "按场景选择功能，点进卡片查看配置与实时预览。",
                            12.5,
                            t.subtle,
                        )
                        .mt(px(4.)),
                    )
                    .child(
                        view()
                            .mt(px(24.))
                            .flex_row()
                            .when(s.layout.get() == Layout::Single, |v| v.flex_col())
                            .gap(px(14.))
                            .child(card(
                                1,
                                "翻译输入",
                                "将输入的文字翻译为指定语言。",
                                "M3 5h12M9 3v2M6 9l6 6M13 5Q11 13 3 17M13 21l4-10 4 10m-6-4h4",
                            ))
                            .child(card(
                                0,
                                "智能润色",
                                "去掉口头语、纠正改口并补全标点。",
                                icon_path(Page::Assistant),
                            )),
                    )
                    .child(
                        view()
                            .mt(px(14.))
                            .flex_row()
                            .gap(px(14.))
                            .child(card(
                                2,
                                "会议纪要",
                                "整理会议摘要、核心观点与待办事项。",
                                icon_path(Page::Transcript),
                            ))
                            .when(s.layout.get() != Layout::Single, |v| {
                                v.child(view().flex_1())
                            }),
                    ),
            ),
        ),
    )
}
