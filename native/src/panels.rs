use crate::{
    application::{ACCENTS, ExecutionMode, Layout, Page, Preferences, Recognition},
    engine::{self, Model, Source, Task},
    picker::{Picker, dropdown},
    state::{Activity, Studio},
    widgets::*,
};
use nsh_core::{file_dialog::OpenDialog, prelude::*};

pub const MEETING_AUDIO: &str = if cfg!(windows) {
    "麦克风 + 系统音频"
} else {
    "麦克风"
};
const MEETING_HINT: &str = if cfg!(windows) {
    "同时录下麦克风和电脑播放的声音，建议戴耳机避免回声。停止录制后自动保存 WAV 并转写。"
} else {
    "录下麦克风的声音。停止录制后自动保存 WAV 并转写。"
};

pub fn tabs(page: Page) -> &'static [&'static str] {
    match page {
        Page::Dictation => &["按键听写", "智能润色", "悬浮球"],
        Page::Captions => &["生成字幕", "实时字幕", "字幕编辑"],
        Page::Transcript => &["上传文件", "实时录音"],
        Page::Assistant => &[
            "翻译输入",
            "选区编辑",
            "智能助手",
            "同声传译",
            "智能润色",
            "会议纪要",
        ],
        Page::Models => &["用途", "本地模型", "供应商", "插件"],
        Page::Lexicon => &["热词与上下文", "本地规则"],
        Page::History => &["本次运行"],
        Page::Developer => &[
            "数据采集",
            "统计",
            "运行记录",
            "智能处理测试",
            "模型测速",
            "原生窗口测试",
            #[cfg(windows)]
            "指向测试",
            "本地模型对比",
        ],
        Page::Settings => &["通用与外观", "麦克风与提示音", "引导与关于"],
    }
}

pub const TRANSLATE: &str = "M3 5h12M9 3v2M6 9l6 6M13 5Q11 13 3 17M13 21l4-10 4 10m-6-4h4";
pub const EDIT: &str = "m15 5 4 4M4 20l1-5L17 3a3 3 0 0 1 4 4L9 19zM13 21h8";
pub const UPLOAD: &str = "M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5";
pub const QUESTION: &str =
    "M21 12a9 9 0 1 0-16.7 4.7L3 21l4.4-1.2A9 9 0 0 0 21 12M9 9a3 3 0 0 1 6 0c0 2-3 2-3 4m0 3v.1";
pub const AUDIO: &str = "M2 10v4m4-8v12m4-15v18m4-14v10m4-12v14m4-10v6";

// 页签标识沿用功能语义，专业目录独立排序，切换模式不会把同一序号解释为另一个动作。
pub fn sections(page: Page) -> Vec<(usize, &'static str, &'static str)> {
    use Page::*;
    match page {
        Dictation => vec![
            (0, "基础", icon_path(Settings)),
            (2, "悬浮球", ORB),
            #[cfg(windows)]
            (6, "鼠标手势", "M4 3l16 7-7 3-3 7z"),
            (1, "智能处理", icon_path(Assistant)),
            (3, "本地规则", icon_path(Lexicon)),
            (4, "快捷短语", EDIT),
            (5, "听写方案", GRID),
        ],
        Captions => vec![
            (1, "基础", icon_path(Settings)),
            (3, "翻译", TRANSLATE),
            (4, "过滤", "M12 2 3 6v6q1 6 9 10 8-4 9-10V6zM6 6l12 11"),
            (5, "样式", "M4 7V4h16v3M12 4v16m-4 0h8"),
            (6, "输出", VOLUME),
            (0, "从录音识别", icon_path(Transcript)),
            (7, "按文稿对齐", "M3 5h18M3 10h11M3 15h18M3 20h9"),
        ],
        Transcript => vec![
            (1, "会议", icon_path(Dictation)),
            (0, "文件", icon_path(Transcript)),
            (2, "识别", icon_path(Settings)),
        ],
        Assistant => [TRANSLATE, EDIT, icon_path(Assistant), AUDIO]
            .into_iter()
            .enumerate()
            .map(|(i, path)| (i, tabs(page)[i], path))
            .collect(),
        Models => {
            let mut sources = vec![
                (0, "用途", GRID),
                (1, "本地模型", "M3 4h18v6H3zM3 14h18v6H3zM6 7h1M6 17h1"),
            ];
            sources.extend(
                engine::cloud::PROVIDERS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, name))| (crate::provider::FIRST + i, *name, icon_path(Models))),
            );
            sources.extend([
            (2, "大模型服务", icon_path(Assistant)),
            (crate::plugins::TAB, "插件", crate::plugins::ICON),
            (
                3,
                "模型对比",
                "M5 6a2 2 0 1 1 0-4 2 2 0 0 1 0 4M5 6v9q0 3 3 3h3m-3-3 3 3-3 3M19 18a2 2 0 1 1 0 4 2 2 0 0 1 0-4M19 18V9q0-3-3-3h-3m3-3-3 3 3 3",
            ),
        ]);
            sources
        }
        Lexicon => vec![
            (0, "热词", "M5 9h15M4 15h15M10 3 6 21M18 3l-4 18"),
            (2, "上下文", icon_path(Lexicon)),
        ],
        Settings => vec![
            (0, "通用", GRID),
            (1, "音频", AUDIO),
            (3, "快捷键", "M2 5h20v14H2zM6 9h1m2 0h1m2 0h1m2 0h1m-9 5h10"),
            (4, "历史与学习", icon_path(History)),
            (2, "诊断与数据", INFO),
        ],
        Developer => [
            "M4 6a8 3 0 1 0 16 0 8 3 0 1 0-16 0m0 0v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0",
            "M4 4v16h16M8 16v-4m5 4V6m5 10V9",
            icon_path(History),
            "M9 3h6M10 3v7L4 20h16l-6-10V3M8 14h8",
            "M2 17a10 10 0 1 1 20 0M12 14l5-6",
            "M3 5h18v14H3zM3 10h18M6 7h1m2 0h1",
            #[cfg(windows)]
            "M3 3l7 18 3-8 8-3zM13 13l7 7",
            "M5 5h14v14H5zM9 9h6v6H9zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, path)| (i, tabs(Developer)[i], path))
        .collect(),
        History => vec![(0, "历史", icon_path(History))],
    }
}

pub fn title(page: Page, id: usize, pro: bool) -> &'static str {
    if pro && let Some((_, name, _)) = sections(page).into_iter().find(|v| v.0 == id) {
        return name;
    }
    tabs(page)[id]
}

pub(crate) fn pref(s: Studio, name: &'static str, key: fn(&mut Preferences) -> &mut bool) -> View {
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
            move |i| {
                reveal();
                s.prefs.update(|p| *key(p) = i)
            },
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
                                    if !s.try_go(Page::Dictation) {
                                        return;
                                    }
                                    s.draft.text.set(text);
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

pub fn polish_switch(s: Studio) -> View {
    switch(
        "启用智能润色",
        move || s.prefs.with(|p| p.polish),
        move || {
            s.prefs.update(|p| {
                if !p.polish
                    && (p.execution == ExecutionMode::Cloud || p.dictation_route().is_some())
                    && p.dictation_service().is_none()
                {
                    s.message.set("请先选择在线润色模型".into());
                    return;
                }
                p.polish = !p.polish;
                if !p.polish {
                    p.clear_polish_access()
                }
            });
        },
    )
    .disabled(move || s.mode_locked())
}

fn ai(s: Studio, pro: bool) -> View {
    if pro {
        return view()
            .child(dropdown(s, Picker::Polish))
            .child(crate::context_panel::controls(s, true))
            .child(dropdown(s, Picker::PolishTiming))
            .child(when(
                move || s.prefs.with(|p| p.polish_min_chars > 0),
                move || {
                    let minimum = move || s.prefs.with(|p| p.polish_min_chars);
                    let control = number_input(
                        "最少文本长度",
                        (1, Preferences::MAX_POLISH_MIN, 10),
                        minimum,
                        move |n| s.prefs.update(|p| p.polish_min_chars = n),
                    );
                    slide(
                        row("最少文本长度", control).tooltip(
                            text(move || {
                                format!(
                                    "少于 {} 个字符时只做本地处理。自动识别选区指令或在非输入区域提问时不受此限制。",
                                    minimum()
                                )
                            })
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(theme().fg)),
                        ),
                        -4.,
                        true,
                        180.,
                    )
                },
            ))
            .child(crate::polish_panel::controls(s))
            .child(row(
                "热词与全局上下文",
                button("前往词库", false, move || s.go(Page::Lexicon)),
            ))
            .child(row(
                "本地规则",
                view()
                    .flex_row()
                    .gap(px(10.))
                    .items_center()
                    .child(button("管理规则", false, move || s.tab.set(3)))
                    .child(switch(
                        "启用本地规则",
                        move || s.prefs.with(|p| p.rules),
                        move || s.prefs.update(|p| p.rules = !p.rules),
                    )),
            ))
            .child(crate::scenes::levels(s));
    }
    view()
        .child(row("启用智能润色", polish_switch(s)))
        .child(when(
            move || {
                s.prefs.with(|p| {
                    p.polish || p.execution == ExecutionMode::Cloud || p.dictation_route().is_some()
                })
            },
            move || view().child(dropdown(s, Picker::Polish)),
        ))
        .child(when(
            move || s.prefs.with(|p| p.polish),
            move || {
                view()
                    .child(crate::scenes::intensity(s))
                    .child(crate::context_panel::controls(s, false))
            },
        ))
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
        .child(row(
            "快捷短语",
            dynamic(move || {
                let count = s.prefs.with(|p| p.snippets.len());
                let label = if count > 0 {
                    format!("{count} 条")
                } else {
                    "去添加".into()
                };
                value(&label, NEXT, move || s.modal.set(Some((Page::Lexicon, 3))))
            }),
        ))
}

fn execution_mode(s: Studio) -> View {
    use ExecutionMode::*;
    let mode = computed(move || s.prefs.with(|p| p.execution));
    let t = theme();
    let blocked = move || s.mode_locked();
    let options = segments(
        &["自定义", "纯本地", "纯云端"],
        move || mode.get() as usize,
        move |i| {
            let next = [Custom, Local, Cloud][i];
            if blocked() || next == mode.get_untracked() {
                return;
            }
            s.switch_execution(next);
        },
    );
    view()
        .child(
            row(
                "运行模式",
                view()
                    .w(px(194.))
                    .max_w(relative(0.74))
                    .disabled(blocked)
                    .child(options),
            )
            .tooltip(line(
                "分别记住自定义、纯本地、纯云端的模型组合，切回自定义自动还原原搭配。",
                12.,
                t.fg,
            )),
        )
        .child(dynamic(move || {
            let notice = match mode.get() {
                Custom => return view(),
                Local => {
                    let models = s.available.get();
                    let mut missing = Vec::new();
                    if !models.speech.contains(&true) {
                        missing.push("本地语音识别");
                    }
                    if !models.text_engine || models.polish.iter().all(|m| *m == Model::Missing) {
                        missing.push("本地润色模型");
                    }
                    if missing.is_empty() {
                        "纯本地已生效，数据不上传云端。".to_owned()
                    } else {
                        format!(
                            "纯本地已生效，但尚未安装{}，对应能力已暂停且不会回落在线。",
                            missing.join("、")
                        )
                    }
                }
                Cloud => {
                    let model = if s.prefs.with(|p| p.default_service().is_none()) {
                        "请先配置默认大模型。"
                    } else {
                        "助手仅在手动提交后发送文本，可能收费。"
                    };
                    format!("仅使用已选云端模型，识别会发送音频，可能收费。{model}")
                }
            };
            slide(
                view().pb(px(4.)).child(line(notice, 12., t.subtle)),
                -4.,
                true,
                180.,
            )
        }))
}
fn uses(s: Studio, pro: bool) -> View {
    view()
        .child(execution_mode(s))
        .child(group("识别"))
        .children(
            [
                Recognition::Dictation,
                Recognition::Captions,
                Recognition::File,
                Recognition::Recording,
            ]
            .map(|usage| dropdown(s, Picker::Asr(usage))),
        )
        .child(group("文本处理"))
        .child(dropdown(s, Picker::DefaultModel))
        .child(when(
            move || s.prefs.with(|p| p.execution == ExecutionMode::Local),
            move || {
                slide(
                    view().child(line(
                        "纯本地模式下不会使用在线默认大模型。",
                        12.,
                        theme().subtle,
                    )),
                    -4.,
                    true,
                    180.,
                )
            },
        ))
        .child(dropdown(s, Picker::Polish))
        .child(dropdown(s, Picker::Usage(Task::Optimize)))
        .when(pro, |v| {
            v.children([Task::Edit, Task::Ask].map(|task| dropdown(s, Picker::Usage(task))))
        })
        .child(dropdown(s, Picker::Usage(Task::Translate)))
        .child(when(
            move || crate::interpret::installed(s),
            move || {
                view().child(group("同声传译")).child(dropdown(
                    s,
                    Picker::Interpret(crate::interpret::Field::Model),
                ))
            },
        ))
        .when(pro, |v| {
            v.child(group("手动处理")).children(
                [Task::Polish, Task::Summary].map(|task| dropdown(s, Picker::Usage(task))),
            )
        })
        .child(when(
            move || s.prefs.with(|p| p.execution == ExecutionMode::Custom),
            move || {
                line(
                    "使用云端识别会发送音频和模型支持的热词或上下文，可能收费。",
                    12.,
                    theme().muted,
                )
            },
        ))
}
pub fn model_actions(s: Studio) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(button("重新扫描", false, move || {
            s.available
                .set(engine::Models::detect(&s.prefs.get_untracked()));
            s.message.set("已重新扫描本地模型".into());
        }))
        .child(secondary("模型目录", move || {
            s.modal.set(Some((Page::Models, 1)))
        }))
}
pub fn model_folder(s: Studio) -> View {
    let t = theme();
    view()
        .flex_col()
        .gap(px(14.))
        .child(dynamic(move || {
            if s.preview {
                return line("本地模型目录", 12., t.muted);
            }
            let dir = engine::model_root(&s.prefs.get());
            line(dir.display().to_string(), 12., t.muted)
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
            "下载的模型保存在测试版中，优先于此目录。本地翻译和纪要需要 SayIt Polish v2.2。",
            12.,
            t.muted,
        ))
}

fn translation(s: Studio, pro: bool) -> View {
    let t = theme();
    let active = move || s.busy.get() == Some((Page::Captions, Activity::Mic));
    let enabled = move || s.prefs.with(|p| p.style.translate);
    let title = if pro { "翻译字幕" } else { "双语翻译" };
    let model = move || {
        dropdown(s, Picker::SubtitleModel).tooltip(line(
            "字幕和助手的翻译输入共用这个模型。大模型的译文会比专用翻译模型晚一些出来。",
            12.,
            t.fg,
        ))
    };
    let fields = move || {
        view()
            .gap(px(2.))
            .child(model())
            .when(pro, |v| {
                v.child(group("语种与显示").pt(px(30.)))
                    .child(dropdown(s, Picker::SourceLanguage(Page::Captions)))
            })
            .when(!pro, |v| {
                v.child(when(
                    move || {
                        s.prefs.with(|p| {
                            let code = p.caption_languages.source.as_str();
                            code != "auto" && !p.translation_targets(true).contains(&code)
                        })
                    },
                    move || dropdown(s, Picker::SourceLanguage(Page::Captions)),
                ))
            })
            .child(dropdown(s, Picker::TargetLanguage(Page::Captions)))
            .child(when(active, move || {
                line("下次开始字幕时应用新语言。", 12., t.muted)
            }))
    };
    view()
        .child(
            row(
                title,
                switch(title, enabled, move || {
                    reveal();
                    s.prefs.update(|p| p.style.translate = !p.style.translate)
                })
                .disabled(active),
            )
            .tooltip(line("每句话识别完成后自动翻译。", 12., t.fg)),
        )
        .child(when(enabled, move || {
            fields().pt(px(2.)).when(pro, |v| {
                v.child(
                    row(
                        "显示方式",
                        segments(
                            &["双语", "仅译文"],
                            move || s.prefs.with(|p| usize::from(p.style.translation_only)),
                            move |i| {
                                reveal();
                                s.prefs.update(|p| p.style.translation_only = i == 1)
                            },
                        )
                        .w(px(130.)),
                    )
                    .tooltip(line(
                        "双语：同时显示原文和译文；仅译文：只显示翻译结果。",
                        12.,
                        t.fg,
                    )),
                )
                .child(when(
                    move || !s.prefs.with(|p| p.style.translation_only),
                    move || {
                        row(
                            "双语顺序",
                            segments(
                                &["原文在上", "译文在上"],
                                move || s.prefs.with(|p| usize::from(!p.style.source_first)),
                                move |i| s.prefs.update(|p| p.style.source_first = i == 0),
                            )
                            .w(px(158.)),
                        )
                    },
                ))
            })
        }))
        .child(when(
            move || pro && !s.captions.text.with(String::is_empty),
            move || {
                view()
                    .child(group("已有字幕"))
                    .child(when(move || !enabled(), fields))
                    .child(pref(s, "双语字幕", |p| &mut p.caption_bilingual))
                    .child(
                        button("翻译字幕", true, move || s.translate_track()).disabled(move || {
                            s.prefs.with(|p| p.check_translation(true).is_err())
                                || s.busy.get().is_some()
                        }),
                    )
                    .child(dynamic(move || {
                        view().child(line(
                            if s.prefs.with(|p| p.cloud_captions()) {
                                "按句发送当前字幕，可能产生费用。"
                            } else {
                                "使用本地模型翻译当前字幕，保留时间轴。"
                            },
                            12.,
                            t.muted,
                        ))
                    }))
            },
        ))
}

fn filter_row(s: Studio) -> View {
    row(
        "词语过滤",
        view()
            .flex_row()
            .items_center()
            .child(dynamic(move || {
                let n = s.prefs.with(|p| {
                    p.filtered_words
                        .lines()
                        .filter(|w| !w.trim().is_empty())
                        .count()
                });
                button(
                    &if n == 0 {
                        "管理".into()
                    } else {
                        format!("管理 ({n})")
                    },
                    false,
                    move || s.modal.set(Some((Page::Captions, 4))),
                )
            }))
            .child(switch(
                "词语过滤",
                move || s.prefs.with(|p| p.filter_captions),
                move || s.prefs.update(|p| p.filter_captions = !p.filter_captions),
            )),
    )
}
fn filters(s: Studio) -> View {
    view()
        .child(group("过滤设置"))
        .child(pref(s, "启用词语过滤", |p| &mut p.filter_captions))
        .child(group("过滤词"))
        .child(setting(
            s,
            "过滤词",
            "每行一个词，匹配后显示为星号",
            145.,
            |p| &mut p.filtered_words,
        ))
        .child(line("下次开始字幕时生效。", 12., theme().muted).mt(px(8.)))
}

pub fn dropzone(s: Studio, page: Page, edit: bool) -> View {
    let t = theme();
    let path = s.media(page);
    let hover = signal(false);
    let pick = move || {
        if page == Page::Models && s.busy.get_untracked().is_some() {
            return;
        }
        if edit {
            s.import_captions()
        } else {
            s.file(page)
        }
    };
    view()
        .on_file_drag_enter(move |_: &FileDragEvent| hover.set(true))
        .on_file_drag_leave(move || hover.set(false))
        .on_file_drop(move |e: &FileDropEvent| {
            hover.set(false);
            if page == Page::Models && s.busy.get_untracked().is_some() {
                return;
            }
            if let Some(file) = e
                .uris
                .first()
                .and_then(|url| nsh_core::access::file_url_path(url))
            {
                if edit {
                    s.open_captions(file)
                } else {
                    s.select_media(page, file)
                }
            } else {
                s.message.set("无法读取拖入的文件".into())
            }
        })
        .child(dynamic(move || {
            if edit {
                if let Some(file) = s.imported.recording.with(|r| r.subtitle_file.clone()) {
                    let format = file
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_uppercase();
                    let count = s.imported.track().len();
                    return action("导入字幕文件", pick)
                        .px(px(14.))
                        .h(px(64.))
                        .gap(px(10.))
                        .bg(rgb(t.surface))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .child(glyph(
                            "M14 2H5v20h14V7l-5-5v5h5M8 12h8M8 16h8",
                            t.accent,
                            16.,
                        ))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .child(
                                    line(
                                        file.file_name().unwrap_or_default().to_string_lossy(),
                                        13.,
                                        t.fg,
                                    )
                                    .truncate(),
                                )
                                .child(line(format!("{format} · {count} 条字幕"), 11.5, t.subtle)),
                        )
                        .child(
                            view()
                                .border_1()
                                .border_color(rgb(t.edge))
                                .rounded(px(6.))
                                .px(px(10.))
                                .h(px(28.))
                                .justify_center()
                                .child(line("导入", 12., t.fg)),
                        );
                }
            } else if let Some(file) = path.get() {
                return row(
                    &file.file_name().unwrap_or_default().to_string_lossy(),
                    secondary("更换", pick),
                );
            }
            let title = if edit {
                "导入已有字幕文件"
            } else if s.layout.get_untracked() == Layout::Pro {
                "选择或拖放音视频文件"
            } else if page == Page::Transcript {
                "选择或拖入录音文件"
            } else {
                "选择或拖入音视频文件"
            };
            action(title, pick)
                .h(px(if s.layout.get_untracked() == Layout::Pro {
                    176.
                } else {
                    106.
                }))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .bg(rgb(t.surface))
                .border_color(move || -> AdaptiveColor {
                    rgb(if hover.get() { t.accent } else { t.edge }).into()
                })
                .flex_col()
                .gap(px(6.))
                .hover(move |v| v.bg(rgb(t.soft)).border_color(rgb(t.accent)))
                .child(
                    view()
                        .items_center()
                        .justify_center()
                        .when(s.layout.get_untracked() == Layout::Pro, |v| {
                            v.rounded_full()
                                .bg(rgb(t.strong))
                                .w(px(46.))
                                .h(px(46.))
                                .mb(px(6.))
                        })
                        .child(glyph(
                            if edit {
                                "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5"
                            } else {
                                UPLOAD
                            },
                            t.muted,
                            if edit { 16. } else { 18. },
                        )),
                )
                .child(line(title, 13., t.fg).font_weight(FontWeight::MEDIUM))
                .when(s.layout.get_untracked() != Layout::Pro, |v| {
                    v.child(line(
                        if edit {
                            "支持 SRT · WebVTT 直接打开精修"
                        } else if page == Page::Transcript {
                            "会议 · 电话 · 访谈 · MP3 / M4A / WAV"
                        } else {
                            "MP4 · MOV · MP3 · WAV · M4A"
                        },
                        12.,
                        t.subtle,
                    ))
                })
        }))
}

fn trigger(s: Studio, pro: bool) -> View {
    let t = theme();
    let polish = computed(move || s.prefs.with(|p| p.polish));
    let usable = computed(move || {
        polish.get()
            && s.prefs.with(|p| {
                p.dictation_service().is_some()
                    || (p.dictation_route().is_none()
                        && p.supports_polish_template()
                        && s.local_status(None) == Model::Current)
            })
    });
    view()
        .child(crate::shortcuts::rows(s))
        .child(row("自动识别意图",view()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(when(
                move||usable.get() && s.prefs.with(|p|p.auto_intent),
                move||button(if pro {"配置"} else {"触发范围"},false,move||s.modal.set(Some(crate::intent_panel::DIALOG)))
            ))
            .child(switch(
                "自动识别意图",
                move || usable.get() && s.prefs.with(|p| p.auto_intent),
                move || s.prefs.update(|p| p.auto_intent = !p.auto_intent),
            ).disabled(move || !usable.get())),
        ).tooltip(line(
            "开启后，语音输入快捷键会按你说的话自动触发允许的助手能力（默认不包含智能助手，避免误触发）。关闭时只做听写。",
            12.,t.fg
        )))
        .child(dynamic(move || {
            if !usable.get() {
                let template = polish.get()
                    && s.prefs
                        .with(|p| p.dictation_route().is_none() && !p.supports_polish_template());
                let (message, label) = if template {
                    ("本地模型需使用内置润色模板后可用。", "去调整")
                } else if polish.get() {
                    ("需先配置可用的智能模型后可用。", "去配置")
                } else {
                    ("开启智能润色后可用。", "去开启")
                };
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .pb(px(8.))
                    .child(line(message, 12., t.subtle))
                    .child(
                        action(label, move || {
                            s.tab.set(1)
                        })
                        .h(px(20.))
                        .px(px(0.))
                        .child(line(label, 12., t.accent)),
                    )
            } else if s.prefs.with(|p| p.auto_intent && p.dictation_service().is_some()) {
                view().pb(px(6.)).child(line("选区指令不受最少字数限制。仅使用已授权的可见文字，在线处理可能收费。",12.,t.muted))
            } else {
                view()
            }
        }))
}

#[cfg(windows)]
fn auto_enter(s: Studio, pro: bool) -> View {
    let name = if pro {
        "自动回车"
    } else {
        "说完自动回车"
    };
    view().child(row(
        name,
        switch(
            name,
            move || s.auto_enter.get(),
            move || s.auto_enter.update(|v| *v = !*v),
        )
        .disabled(move || s.output.get().is_some()),
    )
    .tooltip(line(
        "仅本次运行。悬浮球或鼠标手势听写后，在可核验的空输入框中自动按回车，可能直接发送消息。",
        12.,
        theme().fg,
    ))).child(when(move ||s.auto_enter.get(),move ||line("悬浮球和手势听写后会自动回车，可能直接发送消息。",12.,theme().muted)))
}
fn orb_options(s: Studio, pro: bool) -> View {
    let defaults = crate::application::OrbAppearance::default();
    let body = view();
    #[cfg(windows)]
    let body = body.when(!pro, |v| {
        v.child(crate::gestures::controls(s, false))
            .child(auto_enter(s, false))
    });
    body.child(toggle(
        if pro {
            "启用悬浮球"
        } else {
            "常驻桌面悬浮球"
        },
        move || s.orb.get(),
        move || s.orb.update(|v| *v = !*v),
    ))
    .child(when(
        move || s.orb.get(),
        move || {
            view()
                .child(slider(
                    "大小",
                    (25, 80, 1),
                    defaults.size,
                    move || s.prefs.with(|p| p.orb.size),
                    move |n| s.prefs.update(|p| p.orb.size = n),
                    10,
                    |n| format!("{:.1}%", n as f32 / 10.),
                ))
                .child(slider(
                    "不透明度",
                    (40, 100, 1),
                    defaults.opacity,
                    move || s.prefs.with(|p| p.orb.opacity),
                    move |n| s.prefs.update(|p| p.orb.opacity = n),
                    1,
                    |n| format!("{n}%"),
                ))
                .when(pro, |v| {
                    #[cfg(windows)]
                    let v = v.child(auto_enter(s, true));
                    v
                })
        },
    ))
}

pub fn controls(s: Studio, page: Page, tab: usize, pro: bool) -> View {
    let t = theme();
    let body = view().flex_col();
    match (page, tab) {
        (Page::Dictation, 0) => body
            .child(trigger(s, pro))
            .when(pro, |v| v.child(group("识别").pt(px(34.)).pb(px(10.))))
            .when(!pro, |v| {
                v.child(dropdown(s, Picker::Asr(Recognition::Dictation)))
            })
            .child(dropdown(s, Picker::Microphone))
            .when(cfg!(windows), |v| {
                v.child(
                    pref(s, "识别时静音电脑", |p| &mut p.mute_system_audio).tooltip(line(
                        "听写录音期间临时静音电脑，停止或取消后恢复。原本已静音时保持静音。",
                        12.,
                        t.fg,
                    )),
                )
            })
            .when(pro, |v| {
                v.child(dropdown(s, Picker::Asr(Recognition::Dictation)))
                    .child(dynamic(move || {
                        if s.prefs.with(|p| {
                            !matches!(p.online_asr(Recognition::Dictation), Ok(None))
                                || p.speech_model(Recognition::Dictation)
                                    .built_in_punctuation()
                        }) {
                            return view();
                        }
                        if !s.available.get().punctuation {
                            return row(
                                "自动加标点",
                                button("管理标点模型包", false, move || {
                                    if s.try_go(Page::Models) {
                                        s.tab.set(1)
                                    }
                                }),
                            );
                        }
                        toggle(
                            "自动加标点",
                            move || s.prefs.with(|p| !p.disable_punctuation),
                            move || {
                                s.prefs
                                    .update(|p| p.disable_punctuation = !p.disable_punctuation)
                            },
                        )
                        .tooltip(line(
                            "听写结束后自动补标点。开启智能润色时由大模型处理。",
                            12.,
                            theme().fg,
                        ))
                    }))
                    .child(pref(s, "数字规范化（ITN）", |p| &mut p.digits))
                    .child(row(
                        "热词与上下文",
                        dynamic(move || {
                            let count = s.prefs.with(|p| {
                                p.vocabulary
                                    .lines()
                                    .filter(|w| !w.trim().is_empty())
                                    .count()
                            });
                            let label = if count == 0 {
                                "去词库添加".to_string()
                            } else {
                                format!("{count} 个热词")
                            };
                            action(&label, move || {
                                if s.try_go(Page::Lexicon) {
                                    s.tab.set(0)
                                }
                            })
                            .child(line(label.clone(), 13., t.accent))
                        }),
                    ))
            })
            .when(pro && cfg!(windows), |v| {
                v.child(group("输出").pt(px(34.)).pb(px(10.))).child(
                    row(
                        "输入方式",
                        segments(
                            &["粘贴", "逐字输入"],
                            move || s.prefs.with(|p| usize::from(!p.paste)),
                            move |i| s.prefs.update(|p| p.paste = i == 0),
                        )
                        .w(px(142.)),
                    )
                    .tooltip(line(
                        "剪贴板粘贴适合长中文；个别软件不支持粘贴时改用逐字输入。",
                        12.,
                        t.fg,
                    )),
                )
            }),
        (Page::Dictation, 1) => ai(s, pro),
        (Page::Dictation, 3) => rules(s),
        (Page::Dictation, 4) => snippets(s),
        (Page::Dictation, 5) => profiles(s),
        #[cfg(windows)]
        (Page::Dictation, 6) => crate::gestures::controls(s, true).child(when(
            move || s.gestures.get().active() || s.auto_enter.get(),
            move || auto_enter(s, true),
        )),
        (Page::Dictation, _) => orb_options(s, pro),

        (Page::Transcript, 0) if pro => dropzone(s, page, false),
        (Page::Captions, 0) | (Page::Transcript, 0) => body
            .when(!pro, |v| {
                v.child(dropzone(s, page, false))
                    .child(group(if page == Page::Captions {
                        "生成设置"
                    } else {
                        "转写设置"
                    }))
            })
            .child(dropdown(s, Picker::Asr(Recognition::File)))
            .when(page == Page::Captions, |v| {
                v.when(pro, |v| v.child(dropdown(s, Picker::Usage(Task::Optimize))))
                    .when(!pro, |v| v.child(crate::script::load_row(s)))
                    .child(toggle(
                        "智能排版",
                        move || s.prefs.with(|p| !p.disable_caption_format),
                        move || {
                            s.prefs
                                .update(|p| p.disable_caption_format = !p.disable_caption_format)
                        },
                    ))
                    .when(pro, |v| {
                        v.child(when(
                            move || s.prefs.with(|p| !p.disable_caption_format),
                            move || {
                                view()
                                    .child(slider(
                                        "单行字数",
                                        (12, 32, 1),
                                        22,
                                        move || s.prefs.with(|p| p.line_width()),
                                        move |n| s.prefs.update(|p| p.caption_width = Some(n)),
                                        1,
                                        |n| format!("{n} 字"),
                                    ))
                                    .child(toggle(
                                        "去除行尾标点",
                                        move || s.prefs.with(|p| !p.keep_caption_punctuation),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.keep_caption_punctuation =
                                                    !p.keep_caption_punctuation
                                            })
                                        },
                                    ))
                            },
                        ))
                    })
            })
            .child(row(
                "本地规则",
                view()
                    .flex_row()
                    .items_center()
                    .child(button("管理", false, move || {
                        s.modal.set(Some((Page::Lexicon, 1)))
                    }))
                    .child(switch(
                        "本地规则",
                        move || s.prefs.with(|p| p.media_rules),
                        move || s.prefs.update(|p| p.media_rules = !p.media_rules),
                    )),
            ))
            .when(pro, |v| {
                v.child(view().mt(px(30.)).child(dropzone(s, page, false)))
                    .child(when(
                        move || {
                            s.media(page).with(Option::is_some)
                                || s.busy.get().is_some_and(|v| v.0 == page)
                        },
                        move || view().mt(px(10.)).items_end().child(primary(s, page, 0)),
                    ))
            }),
        (Page::Captions, 1) => body
            .when(pro, |v| {
                v.child(group("触发").pt(px(12.)))
                    .child(crate::shortcuts::caption_row(s))
            })
            .child(group("识别").pt(px(if pro { 30. } else { 0. })))
            .child(dropdown(s, Picker::CaptionSource))
            .child(dropdown(s, Picker::Asr(Recognition::Captions)))
            .when(!pro, |v| {
                v.child(translation(s, pro))
                    .child(filter_row(s))
                    .child(group("样式"))
                    .child(style(s))
            }),
        (Page::Captions, 3) => body.child(translation(s, pro)),
        (Page::Captions, 4) => filters(s),
        (Page::Captions, 5) => style(s),
        (Page::Captions, 6) => crate::broadcast::panel(s),
        (Page::Captions, 7) => crate::script::form(s, !pro),
        (Page::Captions, _) => {
            let doc = s.imported;
            let disabled = move || s.busy.get().is_some() || doc.text.with(String::is_empty);
            body.child(dropzone(s, page, true))
                .child(group("配对与批量调整"))
                .child(row(
                    "关联音视频",
                    dynamic(move || {
                        if let Some(path) = doc.recording.with(|r| r.file.clone()) {
                            let name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            view()
                                .flex_row()
                                .items_center()
                                .child(
                                    line(name.clone(), 12., t.muted)
                                        .max_w(px(116.))
                                        .truncate()
                                        .tooltip(line(name, 12., t.fg)),
                                )
                                .child(
                                    button("移除", false, move || {
                                        doc.recording.update(|r| {
                                            r.file = None;
                                            r.peaks.clear();
                                            r.duration = 0;
                                        })
                                    })
                                    .disabled(move || s.busy.get().is_some()),
                                )
                        } else {
                            button("选择文件", false, move || s.link_media())
                                .disabled(move || s.busy.get().is_some())
                        }
                    }),
                ))
                .child(row(
                    "整体时间偏移",
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            tool("提前 100 毫秒", "M5 12h14", move || s.offset(-100))
                                .disabled(disabled),
                        )
                        .child(
                            text(move || doc.recording.with(|r| format!("{:+}ms", r.offset_ms)))
                                .text_size(px(12.))
                                .text_color(rgb(t.muted))
                                .text_center()
                                .w(px(64.)),
                        )
                        .child(
                            tool("延后 100 毫秒", "M5 12h14M12 5v14", move || {
                                s.offset(100)
                            })
                            .disabled(disabled),
                        ),
                ))
                .child(row(
                    "智能排版",
                    button("应用", false, move || s.adjust_captions(true)).disabled(disabled),
                ))
                .child(row(
                    "本地规则清理",
                    view()
                        .flex_row()
                        .child(button("管理", false, move || {
                            s.modal.set(Some((Page::Lexicon, 1)))
                        }))
                        .child(
                            button("清理", false, move || s.adjust_captions(false))
                                .disabled(disabled),
                        ),
                ))
        }
        (Page::Transcript, 2) => body
            .child(dropdown(s, Picker::Asr(Recognition::File)))
            .child(dropdown(s, Picker::Asr(Recognition::Recording)))
            .child(dropdown(s, Picker::Microphone))
            .child(group("AI 纪要"))
            .child(dropdown(s, Picker::Usage(Task::Summary)))
            .child(summary_style(s)),
        (Page::Transcript, _) => body
            .when(!pro, |v| {
                v.child(group("实时会议录音").pt(px(2.)))
                    .child(
                        row("录制方式", line(MEETING_AUDIO, 12., t.muted)).tooltip(line(
                            MEETING_HINT,
                            12.,
                            t.fg,
                        )),
                    )
                    .child(dropdown(s, Picker::Asr(Recognition::Recording)))
            })
            .when(pro, |v| {
                v.child(
                    row(
                        "录制会议",
                        dynamic(move || match s.busy.get() {
                            Some((Page::Transcript, Activity::Mic)) => view()
                                .flex_row()
                                .gap(px(10.))
                                .items_center()
                                .child(
                                    text(move || crate::application::short_clock(s.elapsed.get()))
                                        .text_size(px(13.))
                                        .text_color(rgb(t.muted)),
                                )
                                .child(stop_button("停止录制", 28., move || s.stop())),
                            Some((Page::Transcript, Activity::Preparing | Activity::Saving)) => {
                                view().child(line(s.status.get(), 12., t.muted))
                            }
                            busy => button("开始录制", true, move || {
                                s.start(Page::Transcript, Source::Live)
                            })
                            .h(px(28.))
                            .disabled(
                                busy.is_some()
                                    || s.prefs
                                        .with(|p| p.online_asr(Recognition::Recording).is_err()),
                            ),
                        }),
                    )
                    .tooltip(line(MEETING_HINT, 12., t.fg)),
                )
            })
            .child(row(
                if pro {
                    "会议录音"
                } else {
                    "录音文件夹"
                },
                {
                    let label = if pro { "打开文件夹" } else { "打开" };
                    action(label, move || {
                        let Some(dir) = s.meetings_dir() else { return };
                        spawn(async move {
                            if let Err(e) = std::fs::create_dir_all(&dir) {
                                s.message.set(format!("无法打开录音文件夹：{e}"));
                                return;
                            }
                            if let Err(e) = nsh_core::element::open_path(dir).await {
                                s.message.set(e)
                            }
                        });
                    })
                    .when(!pro, |v| {
                        v.child(glyph(
                            "M3 8V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v2M3 8v11l4-8h16l-4 9H3Z",
                            t.muted,
                            14.,
                        ))
                    })
                    .child(line(label, 12., t.muted))
                },
            )),
        (Page::Assistant, 3) => crate::interpret::controls(s, pro),
        (Page::Assistant, _) => {
            let task = Task::assistant(tab).expect("助手操作");
            let body = if tab < 3 {
                crate::template_panel::controls(s, tab, pro)
            } else {
                body.child(dropdown(s, Picker::Usage(task)))
            };
            body.when(task == Task::Polish, |v| v.child(crate::scenes::manual(s)))
                .when(task == Task::Summary, |v| v.child(summary_style(s)))
                .child(when(
                    move || tab >= 3 || s.composing.get(),
                    move || {
                        let editor_panel = view()
                            .when(tab < 3, |v| {
                                v.child(row(
                                    if tab == 1 {
                                        "语音指令"
                                    } else {
                                        "语音输入"
                                    },
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .child(
                                            button("开始录音", false, move || {
                                                s.voice_input(tab)
                                            })
                                            .disabled(move || {
                                                s.prefs.with(|p| {
                                                    p.online_asr(Recognition::Dictation).is_err()
                                                }) || s.busy.get().is_some()
                                            }),
                                        )
                                        .child(
                                            button("收起输入", false, move || {
                                                s.composing.set(false)
                                            })
                                            .disabled(move || s.busy.get().is_some()),
                                        ),
                                ))
                            })
                            .when(task == Task::Edit, |v| {
                                v.child(group("修改要求")).child(editor(
                                    "修改要求",
                                    "例如，改得正式一点",
                                    36.,
                                    move || s.command.get(),
                                    move |v| s.edit_command(v.into()),
                                ))
                            })
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(group(if task == Task::Ask {
                                        "问题"
                                    } else {
                                        "原文"
                                    }))
                                    .child(when(
                                        move || s.assistant.has_previous(),
                                        move || {
                                            button("切换草稿", false, move || {
                                                s.assistant.swap();
                                                s.edited_assistant()
                                            })
                                        },
                                    )),
                            )
                            .child(editor(
                                "助手输入",
                                "输入或粘贴文本",
                                144.,
                                move || s.assistant.text.get(),
                                move |v| {
                                    s.assistant.text.set(v.into());
                                    s.edited_assistant()
                                },
                            ))
                            .child(when(
                                move || s.prefs.with(|p| p.online_label(task).is_some()),
                                move || {
                                    text(move || {
                                        s.prefs.with(|p| {
                                            p.online_label(task)
                                                .map(|service| {
                                                    format!(
                                                        "提交后会将文本和指令发送给 {}，可能收费。",
                                                        service
                                                    )
                                                })
                                                .unwrap_or_default()
                                        })
                                    })
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                                    .mt(px(8.))
                                },
                            ));
                        if tab < 3 {
                            slide(editor_panel, 6., true, 180.)
                        } else {
                            editor_panel
                        }
                    },
                ))
        }
        (Page::Models, 0) => uses(s, pro),
        (Page::Models, 1) => body
            .when(!pro, |v| v.child(model_actions(s)))
            .child(crate::model_list::list(s, pro)),
        (Page::Models, 3) if pro => crate::comparison::panel(s),
        (Page::Models, 3 | crate::plugins::TAB) => crate::plugins::panel(s, pro),
        (Page::Models, id) if pro && crate::provider::provider(id).is_some() => {
            crate::provider::panel(s, id, false)
        }
        (Page::Models, _) => view()
            .when(!pro, |v| v.child(crate::provider::directory(s)))
            .child(crate::services::list(s)),
        (Page::Lexicon, 1) => rules(s),
        (Page::Lexicon, 0) if pro => vocabulary(s),
        (Page::Lexicon, _) => body
            .gap(px(8.))
            .when(tab == 0, |v| {
                v.child(group("热词")).child(setting(
                    s,
                    "热词",
                    "每行一个词，用于本地润色与纪要",
                    166.,
                    |p| &mut p.vocabulary,
                ))
            })
            .when(!pro || tab == 2, |v| {
                v.child(group("上下文")).child(setting(
                    s,
                    "上下文",
                    "提供术语、场景或书写习惯",
                    120.,
                    |p| &mut p.context,
                ))
            }),
        (Page::History, _) => crate::history::page(s),
        (Page::Developer, _) => crate::developer::page(s, tab),
        (Page::Settings, 0) => body
            .when(pro, |v| v.child(crate::startup::panel(s, true)))
            .child(
                view()
                    .mt(px(20.))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(line(if pro { "外观" } else { "界面" }, 12., t.muted))
                    .child(button("恢复默认", false, move || {
                        s.prefs.update(|p| {
                            p.colors = Default::default();
                            p.theme = 0
                        })
                    })),
            )
            .child(mode_switch(s))
            .child(select(
                s,
                if pro { "整体色调" } else { "外观色调" },
                if pro {
                    &["跟随系统", "亮色调", "暗色调"]
                } else {
                    &["跟随系统", "浅色", "深色"]
                },
                |p| &mut p.theme,
            ))
            .when(!pro, |v| {
                v.child(row(
                    "主题色",
                    view()
                        .flex_row()
                        .gap(px(8.))
                        .children(ACCENTS.into_iter().enumerate().map(move |(i, c)| {
                            let name = ["品牌蓝", "紫罗兰", "翡翠绿", "暖橙", "玫瑰红"][i];
                            action(name, move || s.prefs.update(|p| p.colors.accent = c))
                                .rounded_full()
                                .w(px(18.))
                                .h(px(18.))
                                .px(px(0.))
                                .bg(rgb(c))
                                .hover(move |v| v.bg(rgb(c)).scale(1.1))
                                .tooltip(line(name, 12., t.fg))
                                .when(s.prefs.with_untracked(|p| p.colors.accent == c), |v| {
                                    v.outline(px(1.5))
                                        .outline_offset(px(3.))
                                        .outline_color(rgb(t.fg))
                                })
                        }))
                        .items_center()
                        .child(
                            color_picker(s, "自定义主题色", ColorSetting::Accent, true).ml(px(4.)),
                        ),
                ))
            })
            .when(pro, |v| {
                v.child(row(
                    "强调色",
                    color_picker(s, "强调色", ColorSetting::Accent, false),
                ))
                .child(row(
                    "背景色",
                    segments(
                        &["柔和背景", "自定义"],
                        move || s.prefs.with(|p| (!p.colors.soft) as usize),
                        move |i| s.prefs.update(|p| p.colors.soft = i == 0),
                    )
                    .w(px(152.)),
                ))
                .when(!s.prefs.with_untracked(|p| p.colors.soft), |v| {
                    v.child(row(
                        "背景基色",
                        color_picker(s, "背景基色", ColorSetting::Background, false),
                    ))
                })
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(12.))
                        .items_center()
                        .py(px(12.))
                        .child(button("主要操作", true, || {}).h(px(28.)))
                        .child(secondary("次要操作", || {}))
                        .child(
                            view()
                                .rounded_full()
                                .h(px(6.))
                                .w(px(96.))
                                .bg(rgb(t.strong))
                                .child(
                                    view()
                                        .rounded_full()
                                        .h_full()
                                        .w(relative(0.667))
                                        .bg(rgb(s.prefs.with_untracked(|p| p.colors.accent))),
                                ),
                        )
                        .child(
                            view()
                                .rounded(px(6.))
                                .bg(rgb(accent()))
                                .px(px(10.))
                                .py(px(4.))
                                .child(line("当前选中状态", 12., on_accent())),
                        ),
                )
            })
            .when(pro, |v| v.child(crate::about::guide(s, true)))
            .when(!pro, |v| {
                v.child(crate::startup::panel(s, false))
                    .child(crate::history::settings(s, false))
            })
            .when(s.layout.get_untracked() == Layout::Single, |v| {
                v.child(row(
                    "模型与服务",
                    value("管理", NEXT, move || s.go(Page::Models)),
                ))
            }),
        (Page::Settings, 1) => body
            .child(crate::cues::panel(s, pro))
            .when(pro, |v| v.child(crate::lab::panel(s)))
            .when(!pro, |v| v.child(crate::shortcuts::global(s))),
        (Page::Settings, 3) => body
            .child(group("语音输入"))
            .child(crate::shortcuts::rows(s))
            .child(crate::shortcuts::global(s))
            .child(group("实时字幕"))
            .child(crate::shortcuts::caption_row(s))
            .child(group("智能助手"))
            .children(
                (0..3)
                    .map(move |i| crate::shortcuts::assistant_row(s, i, tabs(Page::Assistant)[i])),
            ),
        (Page::Settings, 4) => body.child(crate::history::settings(s, true)).child(row(
            "听写历史",
            value("查看", NEXT, move || s.go(Page::History)),
        )),
        (Page::Settings, _) if pro => crate::about::diagnostics(s),
        (Page::Settings, _) => crate::about::guide(s, false),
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
        let height = if pro {
            30.
        } else if matches!(page, Page::Transcript | Page::Captions) {
            38.
        } else {
            36.
        };
        if let Some((owner, activity)) = s.busy.get() {
            if owner != page {
                return view();
            }
            let label = match activity {
                Activity::Preparing | Activity::Saving => {
                    return view()
                        .h(px(height))
                        .items_center()
                        .justify_center()
                        .child(line(s.status.get(), 13., theme().muted));
                }
                Activity::Mic if s.interpreting.active.get() => "停止同传",
                Activity::Mic if owner == Page::Captions => "结束字幕",
                Activity::Mic if owner == Page::Dictation => "结束听写",
                Activity::Processing => "取消处理",
                Activity::Mic if owner == Page::Transcript => "停止录制并转写",
                Activity::Mic => "结束录音",
                Activity::File => "取消转写",
            };
            return stop_button(label, height, move || s.stop());
        }
        if page == Page::Assistant && tab < 3 && !s.composing.get() {
            return compose_button(s);
        }
        let task = Task::assistant(tab);
        if page == Page::Assistant && task.is_none() || page == Page::Transcript && tab == 2 {
            return view();
        }
        if page == Page::Assistant && task.is_some_and(|task| !s.assistant_ready(task)) {
            return primary_face(action("配置模型", move || s.go(Page::Models)))
                .h(px(height))
                .child(icon(Page::Models, on_accent(), 16.))
                .child(line("配置模型", 13., on_accent()));
        }
        let editing = page == Page::Captions && tab == 2;
        let usage = Recognition::for_source(
            page,
            tab == 7 || tab == 0 && matches!(page, Page::Captions | Page::Transcript),
        );
        if page != Page::Assistant && !editing && s.prefs.with(|p| p.online_asr(usage).is_err()) {
            return primary_face(action("配置识别模型", move || {
                if s.try_go(Page::Models) {
                    s.tab.set(0)
                }
            }))
            .h(px(height))
            .child(line("配置识别模型", 13., on_accent()));
        }
        let align = page == Page::Captions
            && (tab == 7 || !pro && tab == 0 && s.script.with(|v| !v.trim().is_empty()));
        let file = align || tab == 0 && matches!(page, Page::Captions | Page::Transcript);
        let label = match page {
            Page::Transcript if file => "开始转写",
            Page::Captions if editing => "保存字幕修改",
            Page::Captions if align => "开始文稿对齐",
            Page::Captions if file => "生成字幕",
            Page::Assistant => ["开始翻译", "应用修改", "提问", "", "开始润色", "生成纪要"][tab],
            Page::Dictation => "开始听写",
            Page::Captions => "开始字幕",
            _ => "开始录制会议",
        };
        let start = move || match page {
            _ if editing => s.save_captions(),
            _ if file => {
                if let Some(path) = s.media(page).get_untracked() {
                    s.start(page, Source::File(path, Recognition::File))
                }
            }
            Page::Assistant => s.start(
                page,
                Source::Text(task.expect("助手操作"), s.assistant.text.get_untracked()),
            ),
            Page::Dictation => s.start_trial_dictation(),
            _ => s.start(page, Source::Live),
        };
        let disabled = (editing
            && (s.imported.recording.with(|r| r.subtitle_file.is_none())
                || s.imported.text.with(String::is_empty)))
            || (align && crate::script::disabled(s))
            || (file && s.media(page).with(Option::is_none))
            || (page == Page::Assistant && tab == 1 && s.command.with(|v| v.trim().is_empty()))
            || (page == Page::Assistant && s.assistant.text.with(|v| v.trim().is_empty()));
        let t = theme();
        primary_face(action(label, start))
            .h(px(height))
            .disabled(disabled)
            .gap(px(7.))
            .when(
                page == Page::Dictation || page == Page::Transcript && !file,
                |v| {
                    v.child(icon(
                        Page::Dictation,
                        if disabled { t.faint } else { on_accent() },
                        if page == Page::Transcript { 14. } else { 16. },
                    ))
                },
            )
            .child(
                text(label.to_owned())
                    .font_family(FONT)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM),
            )
    })
}

pub fn compose_button(s: Studio) -> View {
    secondary(
        if s.composing.get() {
            "收起输入"
        } else {
            "手动输入"
        },
        move || s.composing.update(|v| *v = !*v),
    )
    .h(px(26.))
}
pub fn more(s: Studio) -> View {
    let t = theme();
    let card = move |i: usize, label: &str, description: &str, path: &str| {
        action(label, move || {
            s.tab.set(i);
            s.more.set(true)
        })
        .flex_1()
        .min_h(px(138.))
        .p(px(20.))
        .gap(px(0.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.surface))
        .flex_col()
        .items_start()
        .justify_between()
        .hover(move |v| v.border_color(rgb(t.edge)).bg(rgb(t.hover)))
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
                .child(
                    view()
                        .flex_row()
                        .gap(px(8.))
                        .items_center()
                        .when_some(crate::shortcuts::assistant_label(s, i), |v, key| {
                            v.child(line(key, 11., t.muted))
                        })
                        .when(i == 3, |v| {
                            v.child(
                                view()
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .rounded(px(4.))
                                    .bg(rgb(t.bg))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .child(line("需插件", 11., t.subtle)),
                            )
                        })
                        .child(glyph(NEXT, t.faint, 16.)),
                ),
        )
        .child(
            line(label, 14.5, t.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(16.)),
        )
        .child(line(description, 12.5, t.muted).mt(px(4.)))
    };
    view().flex_1().child(scroll_fade(
        s.preview,
        view().items_center().px(px(28.)).py(px(36.)).child(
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
                        .when(s.width.get() < 640., |v| v.flex_col())
                        .gap(px(14.))
                        .child(card(
                            0,
                            "翻译输入",
                            "录音或输入文字，确认后翻译为目标语言。",
                            TRANSLATE,
                        ))
                        .child(card(
                            1,
                            "选区编辑",
                            if cfg!(windows) {
                                "选中文本后说出修改指令，未选中时可修改上一次输入。"
                            } else {
                                "粘贴原文，说出修改要求，确认后查看改写结果。"
                            },
                            EDIT,
                        )),
                )
                .child(
                    view()
                        .mt(px(14.))
                        .flex_row()
                        .gap(px(14.))
                        .when(s.width.get() < 640., |v| v.flex_col())
                        .child(card(
                            2,
                            "智能助手",
                            "用语音或文字提问，提交给所选模型。",
                            QUESTION,
                        ))
                        .child(card(
                            3,
                            "同声传译",
                            "边说边翻，用模仿本人的音色实时输出外语语音与双语字幕。",
                            AUDIO,
                        )),
                ),
        ),
    ))
}

pub fn summary_style(s: Studio) -> View {
    select(s, "输出格式", &["纪要", "简报", "待办"], |p| {
        &mut p.summary_style
    })
}
fn style(s: Studio) -> View {
    let pro = s.layout.get_untracked() == Layout::Pro;
    let line_count = move || {
        when(
            move || s.prefs.with(|p| p.style.scroll == 1),
            move || {
                slider(
                    "显示行数",
                    (1, 4, 1),
                    2,
                    move || s.prefs.with(|p| p.style.lines),
                    move |n| s.prefs.update(|p| p.style.lines = n),
                    1,
                    |v| format!("{v} 行"),
                )
            },
        )
    };
    let placement = move || {
        let locked = computed(move || s.prefs.with(|p| p.broadcast.mode != 0));
        let guard = move |v: View| {
            view().relative().child(v).child(when(
                move || locked.get(),
                move || {
                    view()
                        .absolute()
                        .inset(px(0.))
                        .focusable(true)
                        .role(AccessibilityRole::Button)
                        .label("请在 OBS 中调整字幕位置")
                        .tooltip(line(
                            "当前输出到 OBS，请在 OBS 画布中调整字幕的位置。",
                            12.,
                            theme().fg,
                        ))
                        .on_press(move || s.modal.set(Some((Page::Captions, 6))))
                },
            ))
        };
        let center = computed(move || s.prefs.with(|p| p.style.position == 1));
        let position = view().child(dynamic(move || {
            if pro || center.get() {
                dropdown(s, Picker::Anchor)
            } else {
                row(
                    "位置",
                    segments(
                        &["底部", "顶部"],
                        move || s.prefs.with(|p| usize::from(p.style.position == 2)),
                        move |i| {
                            if !locked.get_untracked() {
                                s.prefs.update(|p| p.style.position = i * 2)
                            }
                        },
                    )
                    .w(px(110.))
                    .disabled(move || locked.get()),
                )
            }
        }));
        view()
            .gap(px(2.))
            .child(guard(position))
            .child(when(
                move || locked.get(),
                move || {
                    line(
                        "字幕位置请在 OBS 中调整，其他样式会自动同步。",
                        12.,
                        theme().muted,
                    )
                    .mb(px(8.))
                },
            ))
            .child(guard(
                slider(
                    "位置偏移",
                    (-34, 40, 1),
                    12,
                    move || s.prefs.with(|p| p.style.offset),
                    move |v| {
                        if !locked.get_untracked() {
                            s.prefs.update(|p| p.style.offset = v)
                        }
                    },
                    2,
                    |v| format!("{:.1}%", v as f32 / 2.),
                )
                .opacity(move || if locked.get() { 0.5_f32 } else { 1. }),
            ))
    };
    let title = |label: &str| group(label).pt(px(30.)).pb(px(7.));
    view()
        .gap(px(2.))
        .child(select(
            s,
            "更新方式",
            &["单句替换", "滚动累积"],
            |p| &mut p.style.scroll,
        ))
        .when(!pro, |v| v.child(line_count()).child(placement()))
        .when(pro, |v| {
            v.child(title("文字")).child(dropdown(s, Picker::Font))
        })
        .child(range(
            s,
            "字号",
            (15, 60, 1),
            |p| &mut p.size,
            10,
            |v| format!("{:.1}%", v as f32 / 10.),
        ))
        .when(pro, |v| {
            v.child(color_row(s, "字体颜色", |p| &mut p.ink))
                .child(title("字幕框"))
        })
        .child(range(
            s,
            "字幕宽度",
            (20, 70, 1),
            |p| &mut p.width,
            1,
            |v| format!("{v}%"),
        ))
        .when(pro, |v| {
            v.child(line_count())
                .child(color_row(s, "背景颜色", |p| &mut p.back))
        })
        .child(range(
            s,
            "背景不透明",
            (0, 100, 1),
            |p| &mut p.opacity,
            1,
            |v| format!("{v}%"),
        ))
        .child(range(
            s,
            "圆角",
            (0, 36, 1),
            |p| &mut p.radius,
            1,
            |v| format!("{v}px"),
        ))
        .when(!pro, |v| v.child(presets(s)))
        .when(pro, |v| {
            v.child(title("位置")).child(placement()).child(
                title("动画").tooltip(
                    line(
                        "位移动画控制字幕切换和滚动时的移动效果，淡入动画让新出现的文字逐渐显示。",
                        12.,
                        theme().fg,
                    )
                    .max_w(px(320.)),
                ),
            )
        })
        .child(pref(s, "位移动画", |p| &mut p.style.motion))
        .when(pro, |v| {
            v.child(range(
                s,
                "位移时长",
                (60, 400, 10),
                |p| &mut p.motion_ms,
                1,
                |v| format!("{v}ms"),
            ))
        })
        .when(pro, |v| v.child(dropdown(s, Picker::Motion)))
        .child(pref(s, "淡入动画", |p| &mut p.style.fade))
        .when(pro, |v| {
            v.child(range(
                s,
                "淡入时长",
                (60, 500, 10),
                |p| &mut p.fade_ms,
                1,
                |v| format!("{v}ms"),
            ))
        })
        .when(pro, |v| v.child(dropdown(s, Picker::Fade)))
}

fn range(
    s: Studio,
    name: &'static str,
    (min, max, step): (i32, i32, i32),
    key: fn(&mut crate::application::CaptionStyle) -> &mut i32,
    units: i32,
    format: fn(i32) -> String,
) -> View {
    slider(
        name,
        (min, max, step),
        *key(&mut Default::default()),
        move || s.prefs.with(|p| *key(&mut p.style.clone())),
        move |n| s.prefs.update(|p| *key(&mut p.style) = n),
        units,
        format,
    )
}

pub(crate) fn slider(
    name: &'static str,
    (min, max, step): (i32, i32, i32),
    reset: i32,
    read: impl Fn() -> i32 + 'static,
    write: impl Fn(i32) + Copy + 'static,
    units: i32,
    format: fn(i32) -> String,
) -> View {
    let t = theme();
    let current = computed(read);
    let ratio = move || (current.get() - min) as f32 / (max - min) as f32;
    let width = signal(196f32);
    let hover = signal(false);
    let editing = signal(false);
    let draft = signal(String::new());
    let commit = move || {
        if !editing.get_untracked() {
            return;
        }
        editing.set(false);
        if let Some(next) = slider_value(&draft.get_untracked(), units, (min, max, step))
            && current.get_untracked() != next
        {
            write(next)
        }
    };
    let begin = move || {
        draft.set((current.get_untracked() as f64 / units as f64).to_string());
        editing.set(true);
    };

    let set = move |n: i32| write(n.clamp(min, max));
    let seek = move |x: f32| {
        set(min
            + (((x - 7.) / (width.get_untracked() - 14.).max(1.) * ((max - min) / step) as f32)
                .round() as i32)
                * step)
    };
    row(
        name,
        view()
            .flex_row()
            .items_center()
            .w(px(256.))
            .max_w(relative(0.74))
            .gap(px(8.))
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .relative()
                    .h(px(20.))
                    .px(px(7.))
                    .tooltip(line("双击恢复默认值", 12., t.fg))
                    .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
                    .justify_center()
                    .focusable(true)
                    .label(name)
                    .cursor_pointer()
                    .pointer_events(nsh_core::PointerEvents::BoxOnly)
                    .focus_visible(move |v| v.outline(px(1.)).outline_color(rgb(t.accent)))
                    .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                    .claim_touches(TouchClaim::on_move())
                    .on_responder_move(move |e: &ResponderEvent| seek(e.location.x.0))
                    .on_press(move |e: &PressEvent| {
                        if e.clicks == 2 {
                            set(reset)
                        } else if e.clicks == 1 {
                            seek(e.position.x.0)
                        }
                    })
                    .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
                        "Home" => set(min),
                        "End" => set(max),
                        "ArrowLeft" | "ArrowDown" => set(current.get_untracked() - step),
                        "ArrowRight" | "ArrowUp" => set(current.get_untracked() + step),
                        _ => {}
                    })
                    .child(
                        view().rounded_full().h(px(4.)).bg(rgb(t.strong)).child(
                            view()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(accent()))
                                .w(move || Length::from(relative(ratio()))),
                        ),
                    )
                    .child(
                        view()
                            .absolute()
                            .left(move || Length::from(px(ratio() * (width.get() - 14.))))
                            .w(px(14.))
                            .h(px(14.))
                            .transition_transform()
                            .duration(duration(FAST))
                            .ease_out()
                            .scale(move || if hover.get() { 1.12_f32 } else { 1. })
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0x0f172a24))
                            .shadow(vec![layer(1., 4., 0., 0x0000003d)])
                            .bg(rgb(0xffffff)),
                    ),
            )
            .child(dynamic(move || {
                if editing.get() {
                    let input = element_ref();
                    let select = input.clone();
                    on_key_with(
                        "escape",
                        KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            for_focus: true,
                            ..Default::default()
                        },
                        move |_| editing.set(false),
                    );
                    return editor(
                        name,
                        "",
                        22.,
                        move || draft.get(),
                        move |v| draft.set(v.to_owned()),
                    )
                    .element_ref(&input)
                    .auto_focus(true)
                    .on_focus(move || select.select_all())
                    .on_blur(commit)
                    .on_submit(move |_: &str| commit())
                    .w(px(56.))
                    .flex_none()
                    .rounded(px(4.))
                    .px(px(4.))
                    .py(px(0.))
                    .text_right()
                    .text_size(px(12.))
                    .border_color(rgb(t.accent))
                    .into_element();
                }
                action(name, begin)
                    .min_w(px(52.))
                    .flex_none()
                    .h(px(22.))
                    .px(px(4.))
                    .rounded(px(4.))
                    .justify_end()
                    .tooltip(line("点击输入数值", 12., t.fg))
                    .child(
                        text(move || format(current.get()))
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.muted))
                            .text_right(),
                    )
                    .into_element()
            })),
    )
}

// 按显示单位输入，按存储刻度取整；先限幅，避免超长粘贴值在转整数后溢出。
fn slider_value(draft: &str, units: i32, (min, max, step): (i32, i32, i32)) -> Option<i32> {
    let raw = draft
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
        .collect::<String>()
        .parse::<f64>()
        .ok()?;
    if !raw.is_finite() {
        return None;
    }
    let value = (raw * units as f64).clamp(min as f64, max as f64);
    Some(min + ((value - min as f64) / step as f64).round() as i32 * step)
}

#[test]
fn slider_commits_display_units_with_step_and_bounds() {
    assert_eq!(slider_value("2.6%", 10, (15, 60, 1)), Some(26));
    assert_eq!(slider_value("-3.7 dB", 2, (-24, 24, 1)), Some(-7));
    assert_eq!(slider_value("128ms", 1, (60, 400, 10)), Some(130));
    assert_eq!(slider_value("600ms", 1, (60, 400, 10)), Some(400));
    assert_eq!(slider_value("—", 1, (60, 400, 10)), None);
}

type ColorKey = fn(&mut crate::application::CaptionStyle) -> &mut u32;

fn presets(s: Studio) -> View {
    let t = theme();
    let swatches = [
        ("纯黑高对比", 0x05070a, 0xffffff),
        ("深蓝灰", 0x0f172a, 0xf8fafc),
        ("浅色底", 0xffffff, 0x0f172a),
        ("黑底黄字", 0x05070a, 0xfde047),
    ];
    view()
        .child(row(
            "配色预设",
            view()
                .flex_row()
                .gap(px(6.))
                .children(swatches.map(move |(label, back, ink)| {
                    let selected =
                        move || s.prefs.with(|p| p.style.back == back && p.style.ink == ink);
                    action(label, move || {
                        s.prefs.update(|p| {
                            p.style.ink = ink;
                            p.style.back = back
                        })
                    })
                    .tooltip(line(label, 12., t.fg))
                    .w(px(28.))
                    .h(px(24.))
                    .px(px(0.))
                    .rounded(px(5.))
                    .bg(rgb(back))
                    .hover(move |v| v.bg(rgb(back)).opacity(0.84))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .outline(px(1.5))
                    .outline_offset(px(1.))
                    .outline_color(move || -> AdaptiveColor {
                        if selected() {
                            rgb(t.accent).into()
                        } else {
                            rgba(0).into()
                        }
                    })
                    .child(line("A", 12., ink).font_weight(FontWeight::SEMIBOLD))
                })),
        ))
        .child(row(
            "自定义颜色",
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(line("字体", 12., t.muted))
                .child(color_control(s, "字体颜色", |p| &mut p.ink, true))
                .child(line("背景", 12., t.muted).ml(px(6.)))
                .child(color_control(s, "背景颜色", |p| &mut p.back, true)),
        ))
}

fn color_row(s: Studio, name: &'static str, key: ColorKey) -> View {
    row(name, color_control(s, name, key, false))
}

fn color_control(s: Studio, name: &'static str, key: ColorKey, small: bool) -> View {
    color_picker(s, name, ColorSetting::Caption(key), small)
}
#[derive(Clone, Copy)]
enum ColorSetting {
    Caption(ColorKey),
    Accent,
    Background,
}
impl ColorSetting {
    fn read(self, p: &Preferences) -> u32 {
        match self {
            Self::Caption(key) => *key(&mut p.style.clone()),
            Self::Accent => p.colors.accent,
            Self::Background => Theme::resolve(p.colors, dark()).bg,
        }
    }
    fn write(self, p: &mut Preferences, value: u32) {
        match self {
            Self::Caption(key) => *key(&mut p.style) = value,
            Self::Accent => p.colors.accent = value,
            Self::Background => p.colors.background = Some(value),
        }
    }
    fn valid(self, value: u32) -> bool {
        !matches!(self, Self::Background) || readable(value, dark())
    }
}
fn parse_color(s: &str) -> Option<u32> {
    let raw = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(raw, 16).ok()?;
    match raw.len() {
        3 => Some(((n & 0xf00) << 8 | (n & 0xf0) << 4 | (n & 0xf)) * 17),
        6 => Some(n),
        _ => None,
    }
}
fn color_picker(s: Studio, name: &'static str, key: ColorSetting, small: bool) -> View {
    use nsh_core::overlay::{Align, Placement};
    let t = theme();
    let anchor = element_ref();
    let opened = signal(
        s.preview
            && matches!(
                (name, std::env::args().nth(11).as_deref()),
                ("字体颜色", Some("color")) | ("强调色", Some("accent"))
            ),
    );
    let current = computed(move || s.prefs.with(|p| key.read(p)));
    let reset = key.read(&Default::default());
    let changing_theme = !matches!(key, ColorSetting::Caption(_));
    let field = move |color: Signal<u32>, code: Signal<String>, in_popup: bool| {
        effect(move || {
            let c = color.get();
            if parse_color(&code.get_untracked()) != Some(c) {
                code.set(format!("#{c:06X}"))
            }
        });
        let commit = move || {
            let Some(n) = parse_color(&code.get_untracked()) else {
                if !in_popup || !changing_theme {
                    code.set(format!("#{:06X}", color.get_untracked()));
                }
                return;
            };
            if in_popup || key.valid(n) {
                color.set(n);
                code.set(format!("#{n:06X}"));
                if (!in_popup || !changing_theme) && current.get_untracked() != n {
                    s.prefs.update(|p| key.write(p, n))
                }
            }
        };
        let bad = move || parse_color(&code.get()).is_none_or(|c| !key.valid(c));
        editor(
            name,
            "#FFFFFF",
            if changing_theme { 28. } else { 30. },
            move || code.get(),
            move |v| {
                code.set(v.into());
                if let Some(c) = parse_color(v)
                    && v.trim().trim_start_matches('#').len() == 6
                    && (in_popup || !changing_theme)
                {
                    color.set(c);
                    if !changing_theme {
                        s.prefs.update(|p| key.write(p, c))
                    }
                }
            },
        )
        .w(px(if changing_theme { 128. } else { 112. }))
        .py(px(2.))
        .text_size(px(13.))
        .border_color(move || -> AdaptiveColor { rgb(if bad() { RED } else { t.edge }).into() })
        .on_blur(commit)
        .on_submit(move |_: &str| commit())
        .tooltip(line(
            if matches!(key, ColorSetting::Background) {
                if dark() {
                    "暗色调需要足够深的背景"
                } else {
                    "亮色调需要足够浅的背景"
                }
            } else {
                "请输入 3 位或 6 位颜色代码，例如 #369 或 #336699。"
            },
            12.,
            t.fg,
        ))
    };
    let size = if small {
        24.
    } else if changing_theme {
        28.
    } else {
        30.
    };
    let face = action(name, move || opened.update(|v| *v = !*v))
        .element_ref(&anchor)
        .tooltip(line(name, 12., t.fg))
        .w(px(size))
        .h(px(size))
        .p(px(if small { 2. } else { 4. }))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(t.edge))
        .bg(rgb(t.surface))
        .child(
            view()
                .flex_1()
                .h_full()
                .rounded(px(2.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(move || -> AdaptiveColor { rgb(current.get()).into() }),
        );
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .when(!changing_theme, |v| v.flex_row_reverse())
        .when(!small, |v| {
            let saved = signal(current.get_untracked());
            effect(move || saved.set(current.get()));
            v.child(field(
                saved,
                signal(format!("#{:06X}", saved.get_untracked())),
                false,
            ))
        })
        .child(face)
        .child(dynamic(move || {
            if !opened.get() || outgoing() {
                return view().into_element();
            }
            let draft = signal(current.get_untracked());
            let code = signal(format!("#{:06X}", draft.get_untracked()));
            let candidate = computed(move || parse_color(&code.get()));
            if !changing_theme {
                effect(move || draft.set(current.get()));
            }
            let set = move |c| {
                draft.set(c);
                if !changing_theme {
                    s.prefs.update(|p| key.write(p, c))
                }
            };
            let close = move || {
                opened.set(false);
                anchor.focus()
            };
            let panel = view()
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(rgb(t.overlay))
                .shadow(menu_shadow())
                .p(px(14.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(line(name, 13., t.fg))
                        .child(field(draft, code, true)),
                )
                .children([("红", 16), ("绿", 8), ("蓝", 0)].map(
                    move |(channel, shift): (&'static str, u32)| {
                        slider(
                            channel,
                            (0, 255, 1),
                            ((reset >> shift) & 255) as i32,
                            move || ((draft.get() >> shift) & 255) as i32,
                            move |v| {
                                set((draft.get_untracked() & !(255 << shift))
                                    | ((v as u32) << shift))
                            },
                            1,
                            |v| v.to_string(),
                        )
                    },
                ))
                .when(changing_theme, |v| {
                    v.child(when(
                        move || candidate.get().is_none_or(|c| !key.valid(c)),
                        move || {
                            line(
                                if candidate.get().is_none() {
                                    "请输入 3 位或 6 位颜色代码，例如 #369 或 #336699。"
                                } else if dark() {
                                    "暗色调需要足够深的背景，这个颜色下文字会看不清。"
                                } else {
                                    "亮色调需要足够浅的背景，这个颜色下文字会看不清。"
                                },
                                12.,
                                RED,
                            )
                        },
                    ))
                    .child(
                        view()
                            .mt(px(8.))
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                view()
                                    .flex_1()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .h(px(28.))
                                    .bg(move || -> AdaptiveColor { rgb(draft.get()).into() }),
                            )
                            .child(secondary("取消", close))
                            .child(
                                button("确定", true, move || {
                                    if let Some(c) =
                                        candidate.get_untracked().filter(|&c| key.valid(c))
                                    {
                                        close();
                                        if current.get_untracked() != c {
                                            s.prefs.update(|p| key.write(p, c))
                                        }
                                    }
                                })
                                .disabled(move || candidate.get().is_none_or(|c| !key.valid(c))),
                            ),
                    )
                });
            overlay()
                .anchor(&anchor)
                .placement(Placement::Bottom)
                .align(Align::End)
                .offset(px(6.))
                .margin(px(8.))
                .w(px(282.))
                .on_press_outside(move |_: &Point<Points>| opened.set(false))
                .on_cancel(close)
                .child(slide(panel, -4., true, 150.))
                .into_element()
        }))
}

fn remove(label: &str, delete: impl Fn() + 'static + Copy) -> View {
    let asking = signal(false);
    view()
        .child(dynamic(move || {
            if asking.get() {
                view()
                    .flex_row()
                    .child(button("取消", false, move || asking.set(false)))
                    .child(button("确认删除", false, delete))
            } else {
                tool(
                    "删除",
                    "M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
                    move || asking.set(true),
                )
            }
        }))
        .label(label.to_owned())
}
pub fn snippets(s: Studio) -> View {
    let t = theme();
    let search = signal(String::new());
    let test = signal(String::new());
    let items = computed(move || s.prefs.with(|p| p.snippets.clone()));
    view()
        .gap(px(8.))
        .child(pref(s, "启用快捷短语", |p| &mut p.snippets_enabled))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    editor(
                        "搜索短语",
                        "搜索短语",
                        32.,
                        move || search.get(),
                        move |v| search.set(v.into()),
                    )
                    .flex_1(),
                )
                .child(button("新增短语", true, move || {
                    s.modal.set(Some((Page::Dictation, 0)))
                })),
        )
        .child(dynamic(move || {
            let filter = search.get();
            view().children(
                items
                    .get()
                    .into_iter()
                    .enumerate()
                    .filter(|(_, v)| v.trigger.contains(&filter) || v.content.contains(&filter))
                    .map(move |(i, item)| {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .py(px(8.))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(line(item.trigger, 13.5, t.fg))
                                    .child(line(item.content, 12., t.muted).truncate()),
                            )
                            .child(tool("编辑", EDIT, move || {
                                s.modal.set(Some((Page::Dictation, i + 1)))
                            }))
                            .child(remove("删除短语", move || {
                                s.prefs.update(|p| {
                                    p.snippets.remove(i);
                                })
                            }))
                    }),
            )
        }))
        .child(group("匹配测试"))
        .child(editor(
            "测试短语",
            "输入识别结果",
            34.,
            move || test.get(),
            move |v| test.set(v.into()),
        ))
        .child(
            text(move || {
                let value = test.get();
                if value.is_empty() {
                    String::new()
                } else {
                    s.prefs
                        .with(|p| p.snippet(&value))
                        .unwrap_or_else(|| "未匹配".into())
                }
            })
            .font_family(FONT)
            .text_color(rgb(t.muted))
            .text_size(px(13.)),
        )
}
pub fn snippet_form(s: Studio, tab: usize) -> View {
    let index = tab.checked_sub(1);
    let current = index.and_then(|i| s.prefs.with_untracked(|p| p.snippets.get(i).cloned()));
    let trigger = signal(
        current
            .as_ref()
            .map(|v| v.trigger.clone())
            .unwrap_or_default(),
    );
    let content = signal(current.map(|v| v.content).unwrap_or_default());
    let error = signal(String::new());
    let save = move || {
        let trigger = trigger.get_untracked().trim().to_owned();
        if s.prefs.with_untracked(|p| {
            p.snippets
                .iter()
                .enumerate()
                .any(|(i, v)| Some(i) != index && v.trigger == trigger)
        }) {
            error.set("触发词已存在".into());
            return;
        }
        let item = crate::application::Snippet {
            trigger,
            content: content.get_untracked(),
        };
        s.prefs.update(|p| {
            if let Some(i) = index {
                p.snippets[i] = item
            } else {
                p.snippets.push(item)
            }
        });
        s.modal.set(None)
    };
    view()
        .gap(px(10.))
        .child(group("触发词"))
        .child(editor(
            "触发词",
            "说出此词时插入短语",
            34.,
            move || trigger.get(),
            move |v| trigger.set(v.into()),
        ))
        .child(group("短语内容"))
        .child(editor(
            "短语内容",
            "输入完整内容",
            156.,
            move || content.get(),
            move |v| content.set(v.into()),
        ))
        .child(
            text(move || error.get())
                .text_color(rgb(RED))
                .font_family(FONT),
        )
        .child(button("保存", true, save).disabled(move || {
            trigger.with(|v| v.trim().is_empty()) || content.with(|v| v.trim().is_empty())
        }))
}
fn profiles(s: Studio) -> View {
    let name = signal(String::new());
    let items = computed(move || s.prefs.with(|p| p.profiles.clone()));
    let save = move || {
        let value = name.get_untracked().trim().to_owned();
        if items.with_untracked(|list| list.iter().any(|v| v.name == value)) {
            s.message.set("方案名称已存在".into());
            return;
        }
        s.prefs.update(|p| {
            p.profiles.push(crate::application::Profile {
                name: value,
                paste: cfg!(windows).then_some(p.paste),
                polish: p.polish,
                polish_min_chars: Some(p.polish_min_chars),
                auto_intent: Some(p.auto_intent),
                level: p.level,
                app_levels: p.app_levels,
                digits: p.digits,
                rules: p.rules,
                context: p.context.clone(),
            })
        });
        name.set(String::new())
    };
    view()
        .gap(px(12.))
        .child(
            view()
                .flex_row()
                .gap(px(10.))
                .child(
                    editor(
                        "方案名称",
                        "方案名称",
                        32.,
                        move || name.get(),
                        move |v| name.set(v.into()),
                    )
                    .flex_1(),
                )
                .child(
                    button("保存当前方案", true, save)
                        .disabled(move || name.with(|v| v.trim().is_empty())),
                ),
        )
        .child(line(
            if cfg!(windows) {
                "应用方案会切换智能润色、处理时机、整理程度、中文数字转写、本地规则开关、上下文及输入方式。"
            } else {
                "应用方案会切换智能润色、处理时机、整理程度、中文数字转写、本地规则开关及上下文。"
            },
            12.,
            theme().muted,
        ))
        .child(dynamic(move || {
            view().children(
                items
                    .get()
                    .into_iter()
                    .enumerate()
                    .map(move |(i, profile)| {
                        let apply = move || {
                            s.prefs.update(|p| {
                                if let Some(paste) = profile.paste {
                                    p.paste = paste;
                                }
                                let previous = p.polish_min_chars;
                                if let Some(n) = profile.polish_min_chars {
                                    p.polish_min_chars = n.min(Preferences::MAX_POLISH_MIN);
                                }
                                let expanded = !p.polish || p.polish_min_chars < previous;
                                if profile.polish && expanded && p.dictation_route().is_some() {
                                    p.polish = false;
                                    s.message.set(
                                        "已应用方案。如需发送听写文字，请手动开启智能润色。".into(),
                                    );
                                } else {
                                    p.polish = profile.polish;
                                }
                                if let Some(enabled)=profile.auto_intent {p.auto_intent=enabled;}
                                p.rules = profile.rules;
                                p.level = profile.level.min(2);
                                p.app_levels = profile.app_levels;
                                p.digits = profile.digits;
                                if !p.polish||expanded{p.clear_polish_access()}else if p.context!=profile.context{p.polish_consent=None;}
                                p.context = profile.context.clone();
                            })
                        };
                        row(
                            &profile.name,
                            view()
                                .flex_row()
                                .child(button("应用", false, apply).disabled(move||s.mode_locked()))
                                .child(remove("删除方案", move || {
                                    s.prefs.update(|p| {
                                        p.profiles.remove(i);
                                    })
                                })),
                        )
                    }),
            )
        }))
}

fn vocabulary(s: Studio) -> View {
    let words = computed(move || s.prefs.with(|p| p.vocabulary.clone()));
    let draft = signal(String::new());
    let save = move || {
        let mut entries = words
            .get_untracked()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for word in draft
            .get_untracked()
            .split(['，', ',', '、', '\n'])
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            if !entries.iter().any(|v| v == word) {
                entries.push(word.to_owned())
            }
        }
        if entries.len() > 500 {
            s.message.set("热词最多 500 个".into());
            return;
        }
        s.prefs.update(|p| p.vocabulary = entries.join("\n"));
        draft.set(String::new())
    };
    view()
        .child(
            view()
                .flex_row()
                .gap(px(8.))
                .child(
                    editor(
                        "添加热词",
                        "输入热词，回车添加（人名、品牌、专业术语）",
                        30.,
                        move || draft.get(),
                        move |v| draft.set(v.into()),
                    )
                    .flex_1()
                    .on_submit(move |_: &str| save()),
                )
                .child(
                    button("＋ 添加", true, save)
                        .disabled(move || draft.with(|v| v.trim().is_empty())),
                ),
        )
        .child(dynamic(move || {
            let t = theme();
            let terms = words.get();
            if terms.is_empty() {
                return view().items_center().py(px(42.)).child(line(
                    "还没有热词，在上方输入常用人名、品牌名或术语即可添加。",
                    12.5,
                    t.muted,
                ));
            }
            view()
                .flex_row()
                .flex_wrap()
                .pt(px(16.))
                .gap(px(8.))
                .children(terms.lines().enumerate().map(|(i, term)| {
                    view()
                        .flex_row()
                        .items_center()
                        .rounded(px(6.))
                        .bg(rgb(t.surface))
                        .border_1()
                        .border_color(rgb(t.line))
                        .pl(px(8.))
                        .child(line(term, 13., t.fg))
                        .child(remove("删除热词", move || {
                            s.prefs.update(|p| {
                                p.vocabulary = p
                                    .vocabulary
                                    .lines()
                                    .enumerate()
                                    .filter_map(|(n, v)| (n != i).then_some(v))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                        }))
                }))
        }))
}
