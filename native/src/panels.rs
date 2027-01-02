use crate::{
    application::{self, ACCENTS, ExecutionMode, Layout, LocalModelMode, Page, Preferences, Recognition},
    engine::{self, Model, Source, Task},
    picker::{Picker, dropdown},
    state::{Activity, Studio},
    widgets::*,
};
use nsh_core::{Checked, file_dialog::OpenDialog, prelude::*};

pub const MEETING_AUDIO: &str = "麦克风 + 系统音频";
const MEETING_HINT: &str =
    "同时录下麦克风和电脑播放的声音，建议戴耳机避免回声。停止录制后自动保存 WAV 并转写。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SimpleSettingsTab {
    General,
    Appearance,
    Models,
    Sound,
    Update,
    About,
}

pub(crate) struct SimpleSettingsCategory {
    pub tab: SimpleSettingsTab,
    pub label: &'static str,
    pub icon: &'static str,
    pub page: Page,
    pub section_tab: usize,
}

pub(crate) const SIMPLE_SETTINGS_GENERAL: usize = 0;
pub(crate) const SIMPLE_SETTINGS_APPEARANCE: usize = 1;
pub(crate) const SIMPLE_SETTINGS_MODELS: usize = 2;
pub(crate) const SIMPLE_SETTINGS_SOUND: usize = 3;
pub(crate) const SIMPLE_SETTINGS_UPDATE: usize = 4;
pub(crate) const SIMPLE_SETTINGS_ABOUT: usize = 5;

const APPEARANCE_ICON: &str =
    "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5z M3 9h18";
const UPDATE_ICON: &str = "M21 12a9 9 0 1 1-2.64-6.36 M21 3v6h-6";

/// 简易模式设置页六类唯一事实源：窄窗口顶部标签与宽窗口左侧目录共用此名称、顺序与目标映射。
pub(crate) const SIMPLE_SETTINGS: [SimpleSettingsCategory; 6] = [
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::General,
        label: "通用",
        icon: GRID,
        page: Page::Settings,
        section_tab: SIMPLE_SETTINGS_GENERAL,
    },
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::Appearance,
        label: "外观",
        icon: APPEARANCE_ICON,
        page: Page::Settings,
        section_tab: SIMPLE_SETTINGS_APPEARANCE,
    },
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::Models,
        label: "模型",
        icon: icon_path(Page::Models),
        page: Page::Models,
        section_tab: 0,
    },
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::Sound,
        label: "声音",
        icon: VOLUME,
        page: Page::Settings,
        section_tab: SIMPLE_SETTINGS_SOUND,
    },
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::Update,
        label: "更新",
        icon: UPDATE_ICON,
        page: Page::Settings,
        section_tab: SIMPLE_SETTINGS_UPDATE,
    },
    SimpleSettingsCategory {
        tab: SimpleSettingsTab::About,
        label: "关于",
        icon: INFO,
        page: Page::Settings,
        section_tab: SIMPLE_SETTINGS_ABOUT,
    },
];

pub(crate) const SIMPLE_SETTINGS_LABELS: [&str; 6] = [
    SIMPLE_SETTINGS[0].label,
    SIMPLE_SETTINGS[1].label,
    SIMPLE_SETTINGS[2].label,
    SIMPLE_SETTINGS[3].label,
    SIMPLE_SETTINGS[4].label,
    SIMPLE_SETTINGS[5].label,
];

impl SimpleSettingsTab {
    pub(crate) fn index(self) -> usize {
        SIMPLE_SETTINGS
            .iter()
            .position(|c| c.tab == self)
            .unwrap_or(0)
    }

    pub(crate) fn item(self) -> &'static SimpleSettingsCategory {
        &SIMPLE_SETTINGS[self.index()]
    }

    pub(crate) fn from_index(index: usize) -> Self {
        SIMPLE_SETTINGS.get(index).map_or(Self::General, |c| c.tab)
    }

    pub(crate) fn from_state(page: Page, tab: usize) -> Option<Self> {
        match page {
            Page::Models => Some(Self::Models),
            Page::Settings => Some(match tab {
                SIMPLE_SETTINGS_APPEARANCE => Self::Appearance,
                SIMPLE_SETTINGS_SOUND => Self::Sound,
                SIMPLE_SETTINGS_UPDATE => Self::Update,
                SIMPLE_SETTINGS_ABOUT => Self::About,
                _ => Self::General,
            }),
            _ => None,
        }
    }

    pub(crate) fn is_valid_settings_tab(tab: usize) -> bool {
        matches!(
            tab,
            SIMPLE_SETTINGS_GENERAL
                | SIMPLE_SETTINGS_APPEARANCE
                | SIMPLE_SETTINGS_SOUND
                | SIMPLE_SETTINGS_UPDATE
                | SIMPLE_SETTINGS_ABOUT
        )
    }
}

pub fn tabs(page: Page) -> &'static [&'static str] {
    match page {
        Page::Dictation => &["按键听写", "智能润色", "悬浮球"],
        Page::Captions => match crate::i18n::current() {
            crate::i18n::Locale::En => &["Generate", "实时字幕", "字幕编辑"],
            _ => &["生成字幕", "实时字幕", "字幕编辑"],
        },
        Page::Transcript => &["上传文件", "实时录音"],
        Page::Assistant => &[
            "翻译输入",
            "选区编辑",
            "智能助手",
            "同声传译",
            "智能润色",
            "会议纪要",
        ],
        Page::Models => &["用途"],
        Page::Lexicon => &["热词与上下文", "本地规则"],
        Page::History => &["本次运行"],
        Page::Developer => &[
            "数据采集",
            "统计",
            "运行记录",
            "智能处理测试",
            "模型测速",
            "原生窗口测试",
            "指向测试",
            #[cfg(debug_assertions)]
            "本地模型对比",
        ],
        Page::Settings => &SIMPLE_SETTINGS_LABELS,
    }
}

pub const TRANSLATE: &str = "M3 5h12M9 3v2M6 9l6 6M13 5Q11 13 3 17M13 21l4-10 4 10m-6-4h4";
pub const EDIT: &str = "m15 5 4 4M4 20l1-5L17 3a3 3 0 0 1 4 4L9 19zM13 21h8";
pub const UPLOAD: &str = "M12 3v12 M17 8l-5-5-5 5 M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4";
pub const QUESTION: &str =
    "M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719 M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3 M12 17h.01";
pub const AUDIO: &str = "M2 10v3 M6 6v11 M10 3v18 M14 8v7 M18 5v13 M22 10v3";
const POINTER: &str =
    "M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z";

// 页签标识沿用功能语义，专业目录独立排序，切换模式不会把同一序号解释为另一个动作。
pub fn sections(page: Page) -> Vec<(usize, &'static str, &'static str)> {
    use Page::*;
    match page {
        Dictation => vec![
            (0, "基础", icon_path(Settings)),
            (2, "悬浮球", ORB),
            (6, "鼠标手势", POINTER),
            (1, "智能处理", icon_path(Assistant)),
            (3, "本地规则", "M13 5h8 M13 12h8 M13 19h8 M3 17l2 2 4-4 M3 7l2 2 4-4"),
            (4, "快捷短语", "M19 21l-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"),
            (
                5,
                "听写方案",
                "M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12 M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17",
            ),
            #[cfg(windows)]
            (crate::ime_panel::TAB, "输入法", crate::ime_panel::ICON),
        ],
        Captions => vec![
            (1, "基础", icon_path(Settings)),
            (3, "翻译", TRANSLATE),
            (4, "过滤", "M12 2 3 6v6q1 6 9 10 8-4 9-10V6zM6 6l12 11"),
            (5, "样式", "M4 7V4h16v3M12 4v16m-4 0h8"),
            (
                6,
                "输出",
                "M4.9 16.1C1 12.2 1 5.8 4.9 1.9 M7.8 4.7a6.14 6.14 0 0 0-.8 7.5 M14 9a2 2 0 1 1-4 0 2 2 0 0 1 4 0 M16.2 4.8c2 2 2.26 5.11.8 7.47 M19.1 1.9a9.96 9.96 0 0 1 0 14.1 M9.5 18h5 M8 22l4-11 4 11",
            ),
            (0, "从录音识别", icon_path(Transcript)),
            (7, "按文稿对齐", "M3 5h18M3 10h11M3 15h18M3 20h9"),
        ],
        Transcript => vec![
            (
                1,
                "会议",
                "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M16 3.128a4 4 0 0 1 0 7.744 M22 21v-2a4 4 0 0 0-3-3.87 M13 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0",
            ),
            (0, "文件", icon_path(Transcript)),
            (2, "识别", icon_path(Settings)),
        ],
        Assistant => [TRANSLATE, EDIT, QUESTION, AUDIO]
            .into_iter()
            .enumerate()
            .map(|(i, path)| (i, tabs(page)[i], path))
            .collect(),
        Models => {
            let mut sources = vec![
                (0, "用途", icon_path(Settings)),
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
            (2, "上下文", "M3 6h18M3 12h12M3 18h15"),
        ],
        Settings => vec![
            (0, "通用", GRID),
            (
                1,
                "音频",
                "M2 13a2 2 0 0 0 2-2V7a2 2 0 0 1 4 0v13a2 2 0 0 0 4 0V4a2 2 0 0 1 4 0v13a2 2 0 0 0 4 0v-4a2 2 0 0 1 2-2",
            ),
            (3, "快捷键", KEYBOARD),
            (4, "历史与学习", icon_path(History)),
            (
                2,
                "诊断与数据",
                "M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2",
            ),
        ],
        Developer => [
            "M4 6a8 3 0 1 0 16 0 8 3 0 1 0-16 0m0 0v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0",
            "M4 4v16h16M8 16v-4m5 4V6m5 10V9",
            icon_path(History),
            "M9 3h6M10 3v7L4 20h16l-6-10V3M8 14h8",
            "M2 17a10 10 0 1 1 20 0M12 14l5-6",
            "M3 5h18v14H3zM3 10h18M6 7h1m2 0h1",
            POINTER,
            #[cfg(debug_assertions)]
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
    if pro && page == Page::Models && id == crate::provider::CUSTOM_TAB {
        return "大模型服务";
    }
    if pro && let Some((_, name, _)) = sections(page).into_iter().find(|v| v.0 == id) {
        return name;
    }
    tabs(page).get(id).copied().unwrap_or(page.name())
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

pub(crate) fn pref_hint(
    s: Studio,
    name: &'static str,
    hint: impl Into<String>,
    key: fn(&mut Preferences) -> &mut bool,
) -> View {
    toggle_hint(
        name,
        hint,
        move || *key(&mut s.prefs.get()),
        move || {
            s.prefs.update(|p| {
                let v = key(p);
                *v = !*v;
            })
        },
    )
}

fn select_control(
    s: Studio,
    options: &[&str],
    key: fn(&mut Preferences) -> &mut usize,
) -> View {
    fitted_segments(
        options,
        move || *key(&mut s.prefs.get()),
        move |i| {
            reveal();
            s.prefs.update(|p| *key(p) = i)
        },
    )
    .max_w(relative(0.74))
}

fn select(
    s: Studio,
    name: &str,
    options: &[&str],
    key: fn(&mut Preferences) -> &mut usize,
) -> View {
    row(name, select_control(s, options, key))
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
            });
        },
    )
    .disabled(move || s.busy.get() == Some((Page::Dictation, Activity::Mic)))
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
                        row_tooltip(
                            "最少文本长度",
                            tooltip_box(
                                text(move || {
                                    crate::i18n::t(&format!(
                                        "少于 {} 个字符时只做本地处理。自动识别选区指令或在非输入区域提问时不受此限制。",
                                        minimum()
                                    ))
                                    .into_owned()
                                })
                                .font_family(FONT)
                                .text_size(px(12.))
                                .line_height(nsh_core::LineHeight::Multiple(1.45))
                                .text_color(rgb(theme().fg)),
                            ),
                            control,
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
            move || s.prefs.with(|p| p.polish),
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
                let t = theme();
                let enabled = s.prefs.with(|p| p.rules);
                let (label, color) = if enabled {
                    ("已开启", t.accent)
                } else {
                    ("已关闭", t.muted)
                };
                action(label, move || s.modal.set(Some((Page::Lexicon, 1))))
                    .px(px(6.))
                    .mr(px(-6.))
                    .gap(px(6.))
                    .hover(move |v| v.bg(t.surface_bg()))
                    .child(line(label, 13., color).min_w(px(0.)).truncate())
                    .child(glyph(NEXT, t.muted, 14.))
            }),
        ))
        .child(row_hint(
            "快捷短语",
            if cfg!(target_os = "macos") {
                "说出自定义触发词，跳过润色直接展开整段多行内容。"
            } else {
                "说出自定义触发词或在说吧输入法中敲打字短码，直接展开整段多行内容。"
            },
            dynamic(move || {
                let t = theme();
                let (enabled, active) = s.prefs.with(|p| {
                    (
                        p.snippets_enabled,
                        p.snippets.iter().filter(|v| v.enabled).count(),
                    )
                });
                let (label, color) = if !enabled {
                    ("已关闭".to_owned(), t.muted)
                } else if active > 0 {
                    (format!("{active} 条"), t.accent)
                } else {
                    ("去添加".to_owned(), t.muted)
                };
                action(&label, move || s.modal.set(Some((Page::Lexicon, 3))))
                    .px(px(6.))
                    .mr(px(-6.))
                    .gap(px(6.))
                    .hover(move |v| v.bg(t.surface_bg()))
                    .child(line(label, 13., color).min_w(px(0.)).truncate())
                    .child(glyph(NEXT, t.muted, 14.))
            }),
        ))
}

pub(crate) fn execution_segments(s: Studio) -> View {
    use ExecutionMode::*;
    let mode = computed(move || s.prefs.with(|p| p.execution));
    let blocked = move || s.mode_switch_locked();
    fitted_segments(
        &["自定义", "纯本地", "纯云端"],
        move || mode.get() as usize,
        move |i| {
            let next = [Custom, Local, Cloud][i];
            if blocked() || next == mode.get_untracked() {
                return;
            }
            s.switch_execution(next);
        },
    )
}

fn execution_mode(s: Studio) -> View {
    use ExecutionMode::*;
    let mode = computed(move || s.prefs.with(|p| p.execution));
    let t = theme();
    let blocked = move || s.mode_switch_locked();
    let options = execution_segments(s);
    view()
        .child(row_hint(
            "运行模式",
            "分别记住自定义、纯本地、纯云端的模型组合，切回自定义自动还原原搭配。",
            view()
                .max_w(relative(0.74))
                .disabled(blocked)
                .child(options),
        ))
        .child(dynamic(move || {
            match mode.get() {
                Custom => view(),
                Local => {
                    let models = s.available();
                    let _ = s.downloads.extra_installed.get();
                    let extra_packs = crate::packs::installed_extra_packs();
                    let (has_extra_asr, has_extra_polish, apple_ok) = s.prefs.with(|p| {
                        let has_asr = extra_packs.iter().any(|e| {
                            e.kind() == crate::packs::ExtraPackKind::Asr
                                && e.mode(p) != LocalModelMode::Off
                        });
                        let has_pol = extra_packs.iter().any(|e| {
                            e.kind() == crate::packs::ExtraPackKind::Polish
                                && e.mode(p) != LocalModelMode::Off
                        });
                        (has_asr, has_pol, p.apple_speech_enabled())
                    });
                    let mut missing = Vec::new();
                    if !models.speech.contains(&true) && !apple_ok && !has_extra_asr {
                        missing.push("本地语音识别");
                    }
                    if !models.text_engine
                        || (models.polish.iter().all(|m| *m == Model::Missing) && !has_extra_polish)
                    {
                        missing.push("本地润色模型");
                    }
                    let has_missing = !missing.is_empty();
                    let notice = if !has_missing {
                        "纯本地已生效，数据不上传云端。".to_owned()
                    } else {
                        format!(
                            "纯本地已生效，但未安装或未启用{}，对应能力已暂停且不会回落在线。",
                            missing.join("、")
                        )
                    };
                    slide(
                        view()
                            .pb(px(4.))
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(line(notice, 12., t.subtle).flex_1().min_w(px(0.)))
                            .when(has_missing, |v| {
                                v.child(
                                    action("前往本地模型", move || {
                                        if s.try_go(Page::Models) {
                                            s.tab.set(1);
                                        }
                                    })
                                    .px(px(6.))
                                    .h(px(24.))
                                    .child(line("前往本地模型", 12., t.accent)),
                                )
                            }),
                        -4.,
                        true,
                        180.,
                    )
                }
                Cloud => {
                    let (has_asr, has_llm) = s.prefs.with(|p| {
                        let asr = !p
                            .offered_cloud_asr_models(Recognition::Dictation)
                            .is_empty()
                            || !p.custom_asr_choices(Recognition::Dictation).is_empty()
                            || p.plugin_choices(Some(Recognition::Dictation))
                                .next()
                                .is_some();
                        (asr, !p.services.is_empty())
                    });
                    let mut missing = Vec::new();
                    if !has_asr {
                        missing.push("云端识别模型");
                    }
                    if !has_llm {
                        missing.push("默认大模型");
                    }
                    let notice = if missing.is_empty() {
                        "仅使用已选云端模型，识别会发送音频，助手仅在手动提交后发送文本，可能收费。"
                            .to_owned()
                    } else {
                        format!(
                            "纯云端已生效，但尚未配置{}，对应能力暂不可用。",
                            missing.join("、")
                        )
                    };
                    slide(
                        view().pb(px(4.)).child(line(notice, 12., t.subtle)),
                        -4.,
                        true,
                        180.,
                    )
                }
            }
        }))
}
#[derive(Clone)]
pub(crate) struct UsageIssue {
    pub(crate) text: String,
    pub(crate) is_err: bool,
    pub(crate) action: Option<(&'static str, usize, Option<String>)>,
}

fn matches_plugin_model_id(
    ext: &crate::engine::cloud::wire::Extension,
    model_id: &str,
    selected: &str,
) -> bool {
    selected == model_id
        || selected == format!("plugin:{}:{}", ext.id, model_id)
        || selected == format!("plugin:{}:{}:{}", ext.id, ext.digest, model_id)
}

fn provider_tab_for_key(p: &Preferences, key: &str) -> (usize, Option<String>) {
    if let Some(idx) = engine::cloud::PROVIDERS
        .iter()
        .position(|(k, _)| *k == key)
    {
        return (crate::provider::FIRST + idx, None);
    }
    if p.custom_providers.iter().any(|cp| cp.id == key) {
        return (crate::provider::CUSTOM_TAB, Some(key.to_owned()));
    }
    if let Some(ext) = p
        .extensions
        .iter()
        .find(|ext| format!("plugin:{}", ext.id) == key || ext.id == key)
    {
        return (crate::plugins::TAB, Some(format!("plugin:{}", ext.id)));
    }
    (0, None)
}

fn provider_display_name(p: &Preferences, key: &str) -> String {
    if let Some((_, name)) = engine::cloud::PROVIDERS.iter().find(|(k, _)| *k == key) {
        return (*name).to_owned();
    }
    if let Some(cp) = p.custom_providers.iter().find(|cp| cp.id == key) {
        return cp.display_name.clone();
    }
    if let Some(ext) = p
        .extensions
        .iter()
        .find(|ext| format!("plugin:{}", ext.id) == key || ext.id == key)
    {
        return if ext.display_name.is_empty() {
            ext.provider.clone()
        } else {
            ext.display_name.clone()
        };
    }
    key.to_owned()
}

pub(crate) fn asr_usage_issue(
    p: &Preferences,
    installed: engine::Models,
    usage: Recognition,
) -> Option<UsageIssue> {
    let extra_asr_issue = |local_only: bool| -> Option<Option<UsageIssue>> {
        let extra_id = p
            .selection
            .extra_local_asr
            .get(&usage)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())?;
        if let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
            && extra.kind() == crate::packs::ExtraPackKind::Asr
        {
            if extra.mode(p) == LocalModelMode::Off {
                return Some(Some(UsageIssue {
                    text: format!("{}已关闭，请重新选择或", extra.display_name()),
                    is_err: false,
                    action: Some(("前往启用", 1, None)),
                }));
            }
            return Some(None);
        }
        Some(Some(UsageIssue {
            text: if local_only {
                "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into()
            } else {
                "所选本地模型已卸载或未启用，请重新选择或".into()
            },
            is_err: false,
            action: Some((if local_only { "前往安装" } else { "管理本地模型" }, 1, None)),
        }))
    };
    if p.execution == ExecutionMode::Local {
        if p.online_asr(usage).ok().flatten().is_some() {
            return None;
        }
        if let Some(res) = extra_asr_issue(true) {
            return res;
        }
        let model = p.speech_model(usage);
        let pack = crate::packs::Pack::Speech(model);
        if pack.mode(p) == LocalModelMode::Off || !installed.has(model) {
            return Some(UsageIssue {
                text: "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into(),
                is_err: false,
                action: Some(("前往安装", 1, None)),
            });
        }
        return None;
    }
    match p.online_asr(usage) {
        Ok(Some(_)) => None,
        Ok(None) => {
            if let Some(res) = extra_asr_issue(false) {
                return res;
            }
            let model = p.speech_model(usage);
            let pack = crate::packs::Pack::Speech(model);
            if pack.mode(p) == LocalModelMode::Off || !installed.has(model) {
                Some(UsageIssue {
                    text: "所选本地模型已卸载或未启用，请重新选择或".into(),
                    is_err: false,
                    action: Some(("管理本地模型", 1, None)),
                })
            } else {
                None
            }
        }
        Err(_) => {
            let sel_id = p.selection.online_asr.get(&usage).map(String::as_str)?;
            if let Some(rest) = sel_id.strip_prefix("custom-asr:")
                && let Some((cp_id, _model_id)) = rest.split_once(':')
                && let Some(cp) = p.custom_providers.iter().find(|c| c.id == cp_id)
            {
                let (tab, custom) = provider_tab_for_key(p, cp_id);
                let name = if cp.display_name.trim().is_empty() {
                    cp.id.clone()
                } else {
                    cp.display_name.clone()
                };
                if !p.asr_keys.contains(cp_id) {
                    return Some(UsageIssue {
                        text: format!("{name} 还没有填写密钥。"),
                        is_err: true,
                        action: Some(("去填写", tab, custom)),
                    });
                }
                return Some(UsageIssue {
                    text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
                    is_err: false,
                    action: Some(("前往启用", tab, custom)),
                });
            }
            if let Some(m) = engine::cloud::models().find(|m| m.id == sel_id) {
                if p.hidden_builtin_providers.iter().any(|h| h == &m.provider_id) {
                    return Some(UsageIssue {
                        text: "这个模型已下线，请重新选择。".into(),
                        is_err: true,
                        action: None,
                    });
                }
                let (tab, custom) = provider_tab_for_key(p, &m.provider_id);
                let name = provider_display_name(p, &m.provider_id);
                if !p.asr_keys.contains(&m.provider_id) {
                    return Some(UsageIssue {
                        text: format!("{name} 还没有填写密钥。"),
                        is_err: true,
                        action: Some(("去填写", tab, custom)),
                    });
                }
                return Some(UsageIssue {
                    text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
                    is_err: false,
                    action: Some(("前往启用", tab, custom)),
                });
            }
            if let Some((ext, m)) = p.extensions.iter().find_map(|ext| {
                ext.models
                    .iter()
                    .find(|m| matches_plugin_model_id(ext, &m.id, &sel_id))
                    .map(|m| (ext, m))
            }) {
                let key = ext
                    .credential_provider
                    .as_deref()
                    .unwrap_or(ext.id.as_str());
                let (tab, custom) = provider_tab_for_key(p, key);
                let name = provider_display_name(p, key);
                if !ext.all_keys_saved(&p.asr_keys) {
                    return Some(UsageIssue {
                        text: format!("{name} 还没有填写密钥。"),
                        is_err: true,
                        action: Some(("去填写", tab, custom)),
                    });
                }
                if !p.asr_visibility.get(&m.id).copied().unwrap_or(true) {
                    return Some(UsageIssue {
                        text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
                        is_err: false,
                        action: Some(("前往启用", tab, custom)),
                    });
                }
                return Some(UsageIssue {
                    text: "这个模型已下线，请重新选择。".into(),
                    is_err: true,
                    action: None,
                });
            }
            Some(UsageIssue {
                text: "这个模型已下线，请重新选择。".into(),
                is_err: true,
                action: None,
            })
        }
    }
}

fn service_usage_issue(p: &Preferences, svc: &application::Service) -> Option<UsageIssue> {
    let pid = svc
        .provider_id
        .as_deref()
        .unwrap_or_else(|| crate::services::service_adapter(svc));
    let (tab, custom) = provider_tab_for_key(p, pid);
    let name = provider_display_name(p, pid);
    if svc.endpoint.starts_with("acp:") {
        let ready = p
            .custom_providers
            .iter()
            .find(|cp| cp.id == pid)
            .and_then(|cp| cp.acp.as_ref())
            .is_some_and(|acp| acp.ready);
        if !ready {
            return Some(UsageIssue {
                text: format!("{name} 尚未就绪或未登录。"),
                is_err: true,
                action: Some(("去填写", tab, custom)),
            });
        }
        return None;
    }
    if !p.provider_llm_ready(pid) && !p.asr_keys.contains(pid) {
        return Some(UsageIssue {
            text: format!("{name} 还没有填写密钥。"),
            is_err: true,
            action: Some(("去填写", tab, custom)),
        });
    }
    None
}

fn polish_usage_issue(p: &Preferences, installed: engine::Models) -> Option<UsageIssue> {
    let route = p.dictation_route();
    if p.execution != ExecutionMode::Local {
        if let Some(svc) = p.dictation_service() {
            return service_usage_issue(p, svc);
        }
        if let Some(id) = route
            && !id.is_empty()
            && id != crate::services::FOLLOW
        {
            return Some(UsageIssue {
                text: "这个模型已下线，请重新选择。".into(),
                is_err: true,
                action: None,
            });
        }
        if p.execution == ExecutionMode::Cloud {
            return Some(UsageIssue {
                text: "当前为纯云端模式，请先配置云端大模型。".into(),
                is_err: true,
                action: None,
            });
        }
        if route == Some(crate::services::FOLLOW) {
            return None;
        }
    }
    if let Some(extra_id) = p.extra_local_polish_for(None) {
        if installed.text_engine
            && let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
            && extra.kind() == crate::packs::ExtraPackKind::Polish
        {
            if extra.mode(p) == LocalModelMode::Off {
                return Some(UsageIssue {
                    text: format!("{}已关闭，请重新选择或", extra.display_name()),
                    is_err: false,
                    action: Some(("前往启用", 1, None)),
                });
            }
            if !p.supports_polish_template() {
                return Some(UsageIssue {
                    text: "本地整理模型只支持「场景感知润色」和「通用润色」模板，当前模板请换用大模型。".into(),
                    is_err: true,
                    action: None,
                });
            }
            return None;
        }
        return Some(UsageIssue {
            text: if p.execution == ExecutionMode::Local {
                "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into()
            } else {
                "所选本地模型已卸载或未启用，请重新选择或".into()
            },
            is_err: false,
            action: Some((
                if p.execution == ExecutionMode::Local {
                    "前往安装"
                } else {
                    "管理本地模型"
                },
                1,
                None,
            )),
        });
    }
    let pack = crate::packs::Pack::Text(p.selection.local_polish);
    if installed.local(p.selection.local_polish) == Model::Missing {
        return Some(UsageIssue {
            text: if p.execution == ExecutionMode::Local {
                "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into()
            } else {
                "所选本地模型已卸载或未启用，请重新选择或".into()
            },
            is_err: false,
            action: Some((
                if p.execution == ExecutionMode::Local {
                    "前往安装"
                } else {
                    "管理本地模型"
                },
                1,
                None,
            )),
        });
    }
    if pack.mode(p) == LocalModelMode::Off {
        return Some(UsageIssue {
            text: format!("{}已关闭，请重新选择或", p.selection.local_polish.label()),
            is_err: false,
            action: Some(("前往启用", 1, None)),
        });
    }
    if !p.supports_polish_template() {
        return Some(UsageIssue {
            text: "本地整理模型只支持「场景感知润色」和「通用润色」模板，当前模板请换用大模型。".into(),
            is_err: true,
            action: None,
        });
    }
    None
}

fn local_polish_issue(
    p: &Preferences,
    installed: engine::Models,
    task: Option<Task>,
) -> Option<UsageIssue> {
    if let Some(extra_id) = p.extra_local_polish_for(task) {
        if installed.text_engine
            && let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
            && extra.kind() == crate::packs::ExtraPackKind::Polish
            && (matches!(task, None | Some(Task::Polish)) || !extra.is_legacy_polish())
        {
            if extra.mode(p) == LocalModelMode::Off {
                return Some(UsageIssue {
                    text: format!("{}已关闭，请重新选择或", extra.display_name()),
                    is_err: false,
                    action: Some(("前往启用", 1, None)),
                });
            }
            return None;
        }
        return Some(UsageIssue {
            text: if p.execution == ExecutionMode::Local {
                "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into()
            } else {
                "所选本地模型已卸载或未启用，请重新选择或".into()
            },
            is_err: false,
            action: Some((
                if p.execution == ExecutionMode::Local {
                    "前往安装"
                } else {
                    "管理本地模型"
                },
                1,
                None,
            )),
        });
    }
    let local_m = p.local_model(task);
    let pack = crate::packs::Pack::Text(local_m);
    if installed.local(local_m) == Model::Missing {
        return Some(UsageIssue {
            text: if p.execution == ExecutionMode::Local {
                "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into()
            } else {
                "所选本地模型已卸载或未启用，请重新选择或".into()
            },
            is_err: false,
            action: Some((
                if p.execution == ExecutionMode::Local {
                    "前往安装"
                } else {
                    "管理本地模型"
                },
                1,
                None,
            )),
        });
    }
    if pack.mode(p) == LocalModelMode::Off {
        return Some(UsageIssue {
            text: format!("{}已关闭，请重新选择或", local_m.label()),
            is_err: false,
            action: Some(("前往启用", 1, None)),
        });
    }
    None
}

fn task_usage_issue(p: &Preferences, installed: engine::Models, task: Task) -> Option<UsageIssue> {
    if p.execution == ExecutionMode::Local {
        if task == Task::Ask {
            return Some(UsageIssue {
                text: "纯本地模式下暂停使用（智能助手需要在线大模型）。".into(),
                is_err: false,
                action: None,
            });
        }
        return local_polish_issue(p, installed, Some(task));
    }
    let route = p.route(task);
    if task == Task::Translate
        && let Some(route_id) = route
        && !route_id.is_empty()
        && route_id != crate::services::FOLLOW
    {
        if let Some(m) = engine::cloud::translations().find(|m| m.id == route_id) {
            if p.hidden_builtin_providers.iter().any(|h| h == m.provider) {
                return Some(UsageIssue {
                    text: "这个模型已下线，请重新选择。".into(),
                    is_err: true,
                    action: None,
                });
            }
            let (tab, custom) = provider_tab_for_key(p, m.provider);
            let name = provider_display_name(p, m.provider);
            if !p.asr_keys.contains(m.provider) {
                return Some(UsageIssue {
                    text: format!("{name} 还没有填写密钥。"),
                    is_err: true,
                    action: Some(("去填写", tab, custom)),
                });
            }
            if !p.asr_visibility.get(m.id).copied().unwrap_or(true) {
                return Some(UsageIssue {
                    text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
                    is_err: false,
                    action: Some(("前往启用", tab, custom)),
                });
            }
            return None;
        }
        if let Some((ext, m)) = p.extensions.iter().find_map(|ext| {
            ext.models
                .iter()
                .find(|m| {
                    m.category == "translation" && matches_plugin_model_id(ext, &m.id, route_id)
                })
                .map(|m| (ext, m))
        }) {
            let key = ext
                .credential_provider
                .as_deref()
                .unwrap_or(ext.id.as_str());
            let (tab, custom) = provider_tab_for_key(p, key);
            let name = provider_display_name(p, key);
            if !ext.all_keys_saved(&p.asr_keys) {
                return Some(UsageIssue {
                    text: format!("{name} 还没有填写密钥。"),
                    is_err: true,
                    action: Some(("去填写", tab, custom)),
                });
            }
            if !p.asr_visibility.get(&m.id).copied().unwrap_or(true) {
                return Some(UsageIssue {
                    text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
                    is_err: false,
                    action: Some(("前往启用", tab, custom)),
                });
            }
            return None;
        }
    }
    if task == Task::Optimize && p.is_acp_route(task) {
        return Some(UsageIssue {
            text: "字幕 AI 优化不支持 Agent（ACP），请改选云端或本地模型".into(),
            is_err: true,
            action: None,
        });
    }
    if let Some(svc) = p.service(task) {
        return service_usage_issue(p, svc);
    }
    if let Some(id) = route
        && !id.is_empty()
        && id != crate::services::FOLLOW
    {
        return Some(UsageIssue {
            text: "这个模型已下线，请重新选择。".into(),
            is_err: true,
            action: None,
        });
    }
    // 自定义模式下显式选择本地润色（route == None 且非纯云端）时校验本地模型是否已安装且启用。
    if route.is_none()
        && p.execution == ExecutionMode::Custom
        && matches!(task, Task::Optimize | Task::Edit | Task::Translate)
    {
        return local_polish_issue(p, installed, Some(task));
    }
    None
}

fn live_interpret_usage_issue(p: &Preferences) -> Option<UsageIssue> {
    if p.execution == ExecutionMode::Local {
        return Some(UsageIssue {
            text: "当前为纯本地模式，尚未安装对应本地模型（已暂停，不会回落在线）。".into(),
            is_err: false,
            action: Some(("前往安装", 1, None)),
        });
    }
    let sel = p.interpret.model.trim();
    let target = if sel.is_empty() {
        p.extensions.iter().find_map(|ext| {
            ext.models
                .iter()
                .find(|m| m.category == "liveInterpret")
                .map(|m| (ext, m))
        })
    } else {
        let found = p.extensions.iter().find_map(|ext| {
            ext.models
                .iter()
                .find(|m| {
                    m.category == "liveInterpret" && matches_plugin_model_id(ext, &m.id, sel)
                })
                .map(|m| (ext, m))
        });
        if found.is_none() {
            return Some(UsageIssue {
                text: "这个模型已下线，请重新选择。".into(),
                is_err: true,
                action: None,
            });
        }
        found
    };
    let (ext, m) = target?;
    let key = ext
        .credential_provider
        .as_deref()
        .unwrap_or(ext.id.as_str());
    let (tab, custom) = provider_tab_for_key(p, key);
    let name = provider_display_name(p, key);
    if !ext.all_keys_saved(&p.asr_keys) {
        return Some(UsageIssue {
            text: format!("{name} 还没有填写密钥。"),
            is_err: true,
            action: Some(("去填写", tab, custom)),
        });
    }
    if !p.asr_visibility.get(&m.id).copied().unwrap_or(true) {
        return Some(UsageIssue {
            text: format!("{name} 的该模型未启用，可直接点上方切换，或"),
            is_err: false,
            action: Some(("前往启用", tab, custom)),
        });
    }
    None
}

fn render_usage_issue(s: Studio, issue: Option<UsageIssue>) -> AnyElement {
    let Some(issue) = issue else {
        return view().into_element();
    };
    let t = theme();
    let color = if issue.is_err { t.err } else { t.subtle };
    let msg = line(issue.text, 12., color);
    let content = match issue.action {
        Some((label, tab, custom)) => msg.child(link_button(label, move || {
            s.active_custom_provider.set(custom.clone());
            s.tab.set(tab);
        })),
        None => msg,
    };
    view()
        .pb(px(6.))
        .role(AccessibilityRole::Summary)
        .child(content)
        .into_element()
}

fn uses(s: Studio, pro: bool) -> View {
    let remote_ocr = computed(move || {
        s.prefs.with(|p| {
            p.execution != ExecutionMode::Local
                && !p.ocr_model.is_empty()
                && p.ocr_plugins().any(|c| c.id == p.ocr_model)
        })
    });
    view()
        .child(execution_mode(s))
        .child(group("识别"))
        .children(
            [
                (
                    Recognition::Dictation,
                    Some("边说边识别，说完很快出字，准确优先。"),
                ),
                (Recognition::Captions, Some("边说边出字，要求速度快。")),
                (Recognition::File, None),
            ]
            .map(move |(usage, hint)| {
                view()
                    .child(
                        dropdown(s, Picker::Asr(usage))
                            .when_some(hint, |v, h| v.tooltip(tip(h))),
                    )
                    .child(dynamic(move || {
                        let installed = s.installed.get();
                        let _ = s.downloads.extra_installed.get();
                        let issue = s.prefs.with(|p| asr_usage_issue(p, installed, usage));
                        render_usage_issue(s, issue)
                    }))
            }),
        )
        .when(pro, |v| {
            v.child(
                dropdown(s, Picker::ScreenText).tooltip(tooltip_box(dynamic(move || {
                    let hint = if remote_ocr.get() {
                        "场景感知截图会发送给该第三方 OCR 供应商；首次选择需要确认。"
                    } else if cfg!(windows) {
                        "使用内置 PP-OCRv6 Tiny 本地模型，模型仅在识别期间加载。"
                    } else {
                        "使用系统自带的文字识别，不会向第三方发送截图。"
                    };
                    line(hint, 12., theme().fg)
                }))),
            )
        })
        .child(group("文本处理"))
        .child(dropdown(s, Picker::DefaultModel).tooltip(tip("没有单独选择模型的功能会使用它，例如选了「跟随默认大模型」的语音输入整理和助手。")))
        .child(dynamic(move || {
            let issue = s.prefs.with(|p| {
                if p.execution == ExecutionMode::Local {
                    return Some(UsageIssue {
                        text: "纯本地模式下不会使用在线默认大模型。".into(),
                        is_err: false,
                        action: None,
                    });
                }
                if let Some((provider_id, _)) = p.pending_default() {
                    let (tab, custom) = provider_tab_for_key(p, provider_id);
                    let name = provider_display_name(p, provider_id);
                    return Some(UsageIssue {
                        text: format!("{name} 还没有填写密钥。"),
                        is_err: true,
                        action: Some(("去填写", tab, custom)),
                    });
                }
                p.default_service()
                    .and_then(|svc| service_usage_issue(p, svc))
            });
            render_usage_issue(s, issue)
        }))
        .child(dropdown(s, Picker::Polish))
        .child(dynamic(move || {
            let installed = s.installed.get();
            let _ = s.downloads.extra_installed.get();
            let issue = s.prefs.with(|p| polish_usage_issue(p, installed));
            render_usage_issue(s, issue)
        }))
        .child(dropdown(s, Picker::Usage(Task::Optimize)))
        .child(dynamic(move || {
            let installed = s.installed.get();
            let _ = s.downloads.extra_installed.get();
            let issue = s.prefs.with(|p| task_usage_issue(p, installed, Task::Optimize));
            render_usage_issue(s, issue)
        }))
        .when(pro, |v| {
            v.children([Task::Edit, Task::Ask].map(move |task| {
                view()
                    .child(dropdown(s, Picker::Usage(task)))
                    .child(dynamic(move || {
                        let installed = s.installed.get();
                        let _ = s.downloads.extra_installed.get();
                        let issue = s.prefs.with(|p| task_usage_issue(p, installed, task));
                        render_usage_issue(s, issue)
                    }))
            }))
        })
        .child(dropdown(s, Picker::Usage(Task::Translate)).tooltip(tip("助手翻译输入使用的模型。可选专用翻译模型、大模型或 Agent。")))
        .child(dynamic(move || {
            let installed = s.installed.get();
            let _ = s.downloads.extra_installed.get();
            let issue = s.prefs.with(|p| task_usage_issue(p, installed, Task::Translate));
            render_usage_issue(s, issue)
        }))
        .child(when(
            move || crate::interpret::installed(s),
            move || {
                view()
                    .child(group("同声传译"))
                    .child(
                        dropdown(s, Picker::Interpret(crate::interpret::Field::Model)).tooltip(
                            tip(
                                "声音克隆实时语音翻译模型；由已安装的同声传译插件提供。",
                            ),
                        ),
                    )
                    .child(dynamic(move || {
                        let issue = s.prefs.with(live_interpret_usage_issue);
                        render_usage_issue(s, issue)
                    }))
            },
        ))
}
pub fn model_actions(s: Studio) -> View {
    let scanning = signal(false);
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            button("重新扫描", false, move || {
                if scanning.get_untracked() {
                    return;
                }
                scanning.set(true);
                let prefs = s.prefs.get_untracked();
                s.downloads.refresh_extra();
                s.downloads.refresh_online_catalog();
                s.spawn_app(async move {
                    let res = nsh_core::element::blocking(move || {
                        let mut issues: Vec<(String, String)> =
                            crate::packs::verify_installed_hashes(&prefs)
                                .into_iter()
                                .map(|(pack, err)| (pack.manifest().name.clone(), err))
                                .collect();
                        issues.extend(
                            crate::packs::verify_installed_extra_hashes()
                                .into_iter()
                                .map(|(_, name, err)| (name, err)),
                        );
                        let detected = engine::Models::detect(&prefs);
                        (detected, issues)
                    })
                    .await;
                    scanning.try_set(false);
                    match res {
                        Ok((detected, issues)) => {
                            let _ = s.installed.try_set(detected);
                            if let Some((name, err)) = issues.first() {
                                let sep = if crate::i18n::current() == crate::i18n::Locale::En {
                                    ": "
                                } else {
                                    "："
                                };
                                let _ = s.message.try_set(format!(
                                    "{}{sep}{}",
                                    crate::i18n::t(name),
                                    crate::i18n::t(err)
                                ));
                            } else {
                                let _ = s.message.try_set("已重新扫描并校验本地模型".into());
                            }
                        }
                        Err(e) => {
                            let _ = s.message.try_set(format!("重新扫描失败：{e}"));
                        }
                    }
                });
            })
            .disabled(move || scanning.get()),
        )
        .child(crate::plugins::install_package_button(s, false))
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
                    s.spawn_app(async move {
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
            if crate::identity::IS_BETA {
                "下载的模型保存在测试版中，优先于此目录。本地翻译和纪要需要对应的 SayIt Polish 本地模型。"
            } else {
                "下载的模型保存在应用数据目录中，优先于此目录。本地翻译和纪要需要对应的 SayIt Polish 本地模型。"
            },
            12.,
            t.muted,
        ))
}

fn translation(s: Studio, pro: bool) -> View {
    let enabled = move || s.prefs.with(|p| p.style.translate);
    let title = if pro { "翻译字幕" } else { "双语翻译" };
    let model = move || {
        dropdown(s, Picker::SubtitleModel).tooltip(tip("用于实时双语字幕翻译。大模型的译文会比专用翻译模型晚一些出来。"))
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
    };
    view()
        .child(row_hint(
            title,
            "每句话识别完成后自动翻译。",
            switch(title, enabled, move || {
                reveal();
                s.prefs.update(|p| p.style.translate = !p.style.translate)
            }),
        ))
        .child(when(enabled, move || {
            fields().pt(px(2.)).when(pro, |v| {
                v.child(row_hint(
                    "显示方式",
                    "双语：同时显示原文和译文；仅译文：只显示翻译结果。",
                    fitted_segments(
                        &["双语", "仅译文"],
                        move || s.prefs.with(|p| usize::from(p.style.translation_only)),
                        move |i| {
                            reveal();
                            s.prefs.update(|p| p.style.translation_only = i == 1)
                        },
                    )
                    .max_w(relative(0.74)),
                ))
                .child(when(
                    move || !s.prefs.with(|p| p.style.translation_only),
                    move || {
                        row(
                            "双语顺序",
                            fitted_segments(
                                &["原文在上", "译文在上"],
                                move || s.prefs.with(|p| usize::from(!p.style.source_first)),
                                move |i| s.prefs.update(|p| p.style.source_first = i == 0),
                            )
                            .max_w(relative(0.74)),
                        )
                    },
                ))
            })
        }))
}

fn filter_row(s: Studio) -> View {
    row(
        "词语过滤",
        view()
            .flex_row()
            .items_center()
            .child(dynamic(move || {
                let n = s.prefs.with(|p| p.subtitle_filter.rules.len());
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
                move || s.prefs.with(|p| p.subtitle_filter.enabled),
                move || s.prefs.update(|p| p.subtitle_filter.enabled = !p.subtitle_filter.enabled),
            )),
    )
}

pub fn dropzone(s: Studio, page: Page, edit: bool) -> View {
    let t = theme();
    let path = s.media(page);
    let hover = signal(false);
    let locked = move || s.page_locked(page);
    let locked_untracked = move || s.page_locked_untracked(page);
    let pick = move || {
        if locked_untracked() {
            return;
        }
        if edit {
            s.import_captions()
        } else {
            s.file(page)
        }
    };
    view()
        .on_file_drag_enter(move |e: &FileDragEvent| {
            if locked_untracked() || crate::workspace::has_sayit_uri(&e.uris) {
                return;
            }
            hover.set(true);
        })
        .on_file_drag_leave(move || hover.set(false))
        .on_file_drop(move |e: &FileDropEvent| {
            hover.set(false);
            let sayit_paths = crate::workspace::collect_sayit_paths(&e.uris);
            if !sayit_paths.is_empty() {
                crate::workspace::enqueue_sayit_drop(s, sayit_paths);
                return;
            }
            if locked_untracked() {
                if page != Page::Models {
                    s.message.set("请先结束当前任务".into());
                }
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
                        .disabled(locked)
                        .px(px(14.))
                        .h(px(64.))
                        .gap(px(10.))
                        .bg(t.surface_bg())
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
                                    raw_line(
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
                let fname = file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let size_text = std::fs::metadata(&file)
                    .ok()
                    .map(|m| crate::model_list::bytes(m.len()))
                    .unwrap_or_default();
                let ext = file
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_uppercase())
                    .unwrap_or_default();
                let meta = match (ext.is_empty(), size_text.is_empty()) {
                    (false, false) => format!("{ext} · {size_text}"),
                    (false, true) => ext,
                    (true, false) => size_text,
                    (true, true) => String::new(),
                };
                return view()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(t.surface_bg())
                    .child(
                        view()
                            .w(px(32.))
                            .h(px(32.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(rgb(t.soft))
                            .items_center()
                            .justify_center()
                            .child(glyph(
                                "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Zm0 0v6h6",
                                t.accent,
                                16.,
                            )),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                raw_line(fname, 13., t.fg)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate(),
                            )
                            .when(!meta.is_empty(), |v| v.child(line(meta, 11.5, t.subtle))),
                    )
                    .child(secondary("更换", pick).disabled(locked));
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
                .disabled(locked)
                .h(px(if s.layout.get_untracked() == Layout::Pro {
                    176.
                } else {
                    106.
                }))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .bg(t.surface_bg())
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
                                .bg(t.strong_bg())
                                .w(px(46.))
                                .h(px(46.))
                                .mb(px(6.))
                        })
                        .child(glyph(IMPORT, t.muted, if edit { 16. } else { 18. })),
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
        .child(row_hint(
            "自动识别意图",
            "开启后，语音输入快捷键会按你说的话自动触发允许的助手能力（默认不包含智能助手，避免误触发）。关闭时只做听写。",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(when(
                    move || usable.get() && s.prefs.with(|p| p.auto_intent),
                    move || {
                        button(if pro { "配置" } else { "触发范围" }, false, move || {
                            s.modal.set(Some(crate::intent_panel::DIALOG))
                        })
                    },
                ))
                .child(
                    switch(
                        "自动识别意图",
                        move || usable.get() && s.prefs.with(|p| p.auto_intent),
                        move || s.prefs.update(|p| p.auto_intent = !p.auto_intent),
                    )
                    .disabled(move || !usable.get()),
                ),
        ))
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
            } else {
                view()
            }
        }))
}

fn auto_enter(s: Studio, pro: bool) -> View {
    let name = if pro {
        "自动回车"
    } else {
        "说完自动回车"
    };
    view().child(row_hint(
        name,
        "悬浮球或鼠标手势听写后，在可核验的空输入框中自动按回车，可能直接发送消息。",
        switch(
            name,
            move || s.prefs.with(|p| p.orb.auto_enter),
            move || s.prefs.update(|p| p.orb.auto_enter = !p.orb.auto_enter),
        )
        .disabled(move || s.output.get().is_some()),
    )).child(when(move || s.prefs.with(|p| p.orb.auto_enter), move || line("悬浮球和手势听写后会自动回车，可能直接发送消息。", 12., theme().muted)))
}
fn orb_options(s: Studio, pro: bool) -> View {
    let defaults = crate::application::OrbAppearance::default();
    let body = view().when(!pro, |v| {
        v.child(crate::gestures::controls(s, false))
            .child(auto_enter(s, false))
    });
    body.child(toggle(
        if pro {
            "启用悬浮球"
        } else {
            "常驻桌面悬浮球"
        },
        move || s.prefs.with(|p| p.orb.enabled),
        move || {
            if s.prefs.with_untracked(|p| p.orb.enabled) && crate::orb::is_session_active() {
                s.message.set("请先结束当前悬浮球语音输入".into());
                return;
            }
            s.prefs.update(|p| p.orb.enabled = !p.orb.enabled);
        },
    ))
    .child(when(
        move || s.prefs.with(|p| p.orb.enabled),
        move || {
            view()
                .child(slider(
                    "大小",
                    (
                        crate::application::ORB_SIZE_PERCENT_MIN,
                        crate::application::ORB_SIZE_PERCENT_MAX,
                        1,
                    ),
                    defaults.size,
                    move || s.prefs.with(|p| p.orb.size),
                    move |n| s.prefs.update(|p| p.orb.size = n),
                    1,
                    |n| format!("{n}%"),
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
                .when(pro, |v| v.child(auto_enter(s, true)))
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
            .child(pref_hint(
                s,
                "识别时静音电脑",
                "听写录音期间临时静音电脑，停止或取消后恢复。原本已静音时保持静音。",
                |p| &mut p.mute_system_audio,
            ))
            .when(pro, |v| {
                v.child(dropdown(s, Picker::Asr(Recognition::Dictation)))
                    .child(dynamic(move || {
                        if s.prefs.with(|p| {
                            if !matches!(p.online_asr(Recognition::Dictation), Ok(None)) {
                                return true;
                            }
                            if let Some(extra_id) = p
                                .selection
                                .extra_local_asr
                                .get(&Recognition::Dictation)
                                .map(String::as_str)
                                .filter(|s| !s.trim().is_empty())
                                && let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
                                && extra.kind() == crate::packs::ExtraPackKind::Asr
                                && extra.mode(p) != LocalModelMode::Off
                            {
                                return extra.manifest.data.engine == "transcribe-cpp";
                            }
                            p.speech_model(Recognition::Dictation)
                                .built_in_punctuation()
                        }) {
                            return view();
                        }
                        if !s.available().punctuation {
                            return row(
                                "自动加标点",
                                button("管理标点模型包", false, move || {
                                    if s.try_go(Page::Models) {
                                        s.tab.set(1)
                                    }
                                }),
                            );
                        }
                        toggle_hint(
                            "自动加标点",
                            "听写结束后自动补标点。开启智能润色时由大模型处理。",
                            move || s.prefs.with(|p| !p.disable_punctuation),
                            move || {
                                s.prefs
                                    .update(|p| p.disable_punctuation = !p.disable_punctuation)
                            },
                        )
                    }))
                    .child(when(
                        move || {
                            s.prefs
                                .with(|p| matches!(p.online_asr(Recognition::Dictation), Ok(None)))
                        },
                        move || pref(s, "数字规范化（ITN）", |p| &mut p.digits),
                    ))
                    .child(row(
                        "热词与上下文",
                        dynamic(move || {
                            let count = s.prefs.with(|p| p.hotwords.len());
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
            .when(pro, |v| {
                v.child(group("输出").pt(px(34.)).pb(px(10.)))
                    .child(row_hint(
                        "输入方式",
                        "剪贴板粘贴适合长中文；个别软件不支持粘贴时改用逐字输入。",
                        fitted_segments(
                            &["粘贴", "逐字输入"],
                            move || s.prefs.with(|p| usize::from(!p.paste)),
                            move |i| s.prefs.update(|p| p.paste = i == 0),
                        )
                        .max_w(relative(0.74)),
                    ))
                    .child(row_hint(
                        "预览位置",
                        "唤起语音输入时，预览框停留在当前显示器底部居中，还是出现在鼠标指针附近。",
                        fitted_segments(
                            &["屏幕底部", "鼠标附近"],
                            move || s.prefs.with(|p| usize::from(p.indicator_cursor)),
                            move |i| s.prefs.update(|p| p.indicator_cursor = i == 1),
                        )
                        .max_w(relative(0.74)),
                    ))
                    .child(toggle_hint(
                        "显示音轨波形",
                        crate::i18n::tr3(
                            "关闭后隐藏录音波形与处理中扫描胶囊，仅显示实时文字预览。",
                            "關閉後隱藏錄音波形與處理中掃描膠囊，僅顯示即時文字預覽。",
                            "Hide the recording waveform and processing animation. Live text stays visible.",
                        ),
                        move || s.prefs.with(|p| !p.indicator_hide_waveform),
                        move || {
                            s.prefs
                                .update(|p| p.indicator_hide_waveform = !p.indicator_hide_waveform)
                        },
                    ))
            }),
        (Page::Dictation, 1) => ai(s, pro),
        (Page::Dictation, 3) => crate::rule_panel::panel(s,true),
        (Page::Dictation, 4) => crate::snippet_panel::panel(s, false),
        (Page::Dictation, 5) => crate::profile_panel::panel(s),
        (Page::Dictation, 6) => crate::gestures::controls(s, true),
        #[cfg(windows)]
        (Page::Dictation, crate::ime_panel::TAB) => crate::ime_panel::panel(s),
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
            .when(page == Page::Transcript && !pro, |v| {
                v.child(pref_hint(
                    s,
                    "区分说话人",
                    "自动识别并区分不同发言人，方便会议与电话录音按对话阅读与批量改名。",
                    |p| &mut p.diarization_enabled,
                ))
            })
            .when(page == Page::Captions, |v| {
                v.when(pro, |v| v.child(dropdown(s, Picker::Usage(Task::Optimize))))
                    .when(!pro, |v| v.child(crate::script::load_row(s)))
                    .child(toggle(
                        "智能排版",
                        move || s.prefs.with(|p| !p.disable_caption_format),
                        move || {
                            s.prefs
                                .update(|p| p.disable_caption_format = !p.disable_caption_format);
                            s.reflow_file_documents();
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
                                        move |n| {
                                            s.prefs.update(|p| p.caption_width = Some(n));
                                            s.reflow_file_documents();
                                        },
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
                                            });
                                            s.reflow_file_documents();
                                        },
                                    ))
                            },
                        ))
                    })
            })
            .child(when(
                move || {
                    !(page == Page::Captions
                        && !pro
                        && s.script.with(|v| !v.trim().is_empty()))
                },
                move || {
                    row(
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
                                move || {
                                    s.prefs.update(|p| p.media_rules = !p.media_rules);
                                    s.reflow_file_documents();
                                },
                            )),
                    )
                },
            ))
            .when(pro, |v| {
                v.child(view().mt(px(30.)).child(dropzone(s, page, false)))
                    .child(when(
                        move || {
                            s.media(page).with(Option::is_some)
                                || s.busy.get().is_some_and(|v| v.0 == page)
                                || s.file_busy.get() == Some(page)
                        },
                        move || view().mt(px(10.)).items_end().child(primary(s, page, 0)),
                    ))
            }),
        (Page::Captions, 1) => body
            .when(pro, |v| {
                v.child(group("触发").pt(px(12.)))
                    .child(crate::shortcuts::caption_row(s))
            })
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pt(px(if pro { 30. } else { 0. }))
                    .pb(px(10.))
                    .child(line("识别", 12., t.muted)),
            )
            .child(dropdown(s, Picker::CaptionSource))
            .child(dropdown(s, Picker::Asr(Recognition::Captions)))
            .when(!pro, |v| {
                v.child(translation(s, pro))
                    .child(filter_row(s))
                    .child(group("样式"))
                    .child(style(s))
            }),
        (Page::Captions, 3) => body.child(translation(s, pro)),
        (Page::Captions, 4) => crate::rule_panel::subtitle_filter(s, !pro),
        (Page::Captions, 5) => style(s),
        (Page::Captions, 6) => crate::broadcast::panel(s),
        (Page::Captions, 7) => crate::script::form(s, !pro),
        (Page::Captions, _) => {
            let doc = s.imported;
            let locked = move || s.page_locked(Page::Captions);
            let disabled = move || locked() || doc.text.with(String::is_empty);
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
                                    raw_line(name.clone(), 12., t.muted)
                                        .max_w(px(116.))
                                        .truncate()
                                        .tooltip(tip_raw(name)),
                                )
                                .child(
                                    button("移除", false, move || {
                                        doc.recording.update(|r| {
                                            r.file = None;
                                            r.peaks.clear();
                                            r.duration = 0;
                                        })
                                    })
                                    .disabled(locked),
                                )
                        } else {
                            button("选择文件", false, move || s.link_media())
                                .disabled(locked)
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
                    button("应用", false, move || s.adjust_captions(crate::rules::Adjustment::Typography)).disabled(disabled),
                ))
                .child(row(
                    "本地规则清理",
                    view()
                        .flex_row()
                        .child(button("管理", false, move || {
                            s.modal.set(Some((Page::Lexicon, 1)))
                        }))
                        .child(
                            button("清理", false, move || s.adjust_captions(crate::rules::Adjustment::Enabled))
                                .disabled(disabled),
                        ),
                ))
        }
        (Page::Transcript, 2) => {
            let lang_check = move |code: &'static str, label: &'static str| {
                let checked = move || {
                    s.prefs.with(|p| {
                        if code.is_empty() {
                            p.transcription_language_hints.is_empty()
                        } else {
                            p.transcription_language_hints
                                .iter()
                                .any(|item| item == code)
                        }
                    })
                };
                let flip = move || {
                    s.prefs.update(|p| {
                        if code.is_empty() {
                            p.transcription_language_hints.clear();
                        } else if let Some(pos) = p
                            .transcription_language_hints
                            .iter()
                            .position(|item| item == code)
                        {
                            p.transcription_language_hints.remove(pos);
                        } else {
                            p.transcription_language_hints.push(code.to_owned());
                        }
                    })
                };
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(checkbox(label, checked, flip).ml(px(-9.)))
                    .child(
                        view()
                            .cursor_pointer()
                            .on_press(flip)
                            .child(line(label, 13., t.fg)),
                    )
            };
            let saved_count = computed(move || s.prefs.with(|p| p.speaker_count));
            let speaker_draft = signal(
                saved_count
                    .get_untracked()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            );
            effect(move || {
                let saved = saved_count
                    .get()
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                if speaker_draft.get_untracked() != saved {
                    speaker_draft.set(saved);
                }
            });
            let commit_speakers = move || {
                let raw = speaker_draft.get_untracked();
                let trimmed = raw.trim();
                let next = if trimmed.is_empty() {
                    None
                } else if let Some(parsed) = trimmed.parse::<u32>().ok().filter(|n| *n > 0) {
                    Some(parsed.clamp(2, 100))
                } else {
                    // 非法非数字输入回退至原已保存值，避免静默清空有效人数。
                    s.prefs.with_untracked(|p| p.speaker_count)
                };
                let display = next.map(|n| n.to_string()).unwrap_or_default();
                speaker_draft.set(display);
                if s.prefs.with_untracked(|p| p.speaker_count != next) {
                    s.prefs.update(|p| p.speaker_count = next);
                }
            };
            let diarization_off = move || s.prefs.with(|p| !p.diarization_enabled);
            body.child(dropdown(s, Picker::Asr(Recognition::File)))
                .child(row_hint(
                    "语种提示",
                    "指定录音中的主要语言可提升识别准确度；多语混说或不确定时保持「自动」即可。",
                    view()
                        .flex_row()
                        .flex_wrap()
                        .justify_end()
                        .items_center()
                        .gap(px(14.))
                        .child(lang_check("", "自动"))
                        .child(lang_check("zh", "中文"))
                        .child(lang_check("en", "英文"))
                        .child(lang_check("ja", "日语")),
                ))
                .child(group("说话人"))
                .child(pref_hint(
                    s,
                    "说话人分离",
                    "自动区分不同发言人并在转写结果中按说话人分段标注，适合会议与访谈录音。",
                    |p| &mut p.diarization_enabled,
                ))
                .child(
                    row_hint(
                        "说话人数",
                        "留空自动判断；开启说话人分离后可填 2 到 100。",
                        editor(
                            "说话人数",
                            "自动",
                            32.,
                            move || speaker_draft.get(),
                            move |v| speaker_draft.set(v.to_owned()),
                        )
                        .w(px(128.))
                        .max_length(4u32)
                        .text_size(px(13.))
                        .disabled(diarization_off)
                        .on_blur(commit_speakers)
                        .on_submit(move |_: &str| commit_speakers()),
                    )
                    .opacity(move || if diarization_off() { 0.45_f32 } else { 1. }),
                )
        }
        (Page::Transcript, _) => body
            .when(!pro, |v| {
                v.child(group("实时会议录音").pt(px(2.)))
                    .child(row_hint(
                        "录制方式",
                        MEETING_HINT,
                        line(MEETING_AUDIO, 12., t.muted),
                    ))
                    .child(dropdown(s, Picker::Asr(Recognition::File)))
                    .child(pref_hint(
                        s,
                        "录后区分说话人",
                        "停止录制后自动以文件模式转写并区分发言人。",
                        |p| &mut p.diarization_enabled,
                    ))
            })
            .when(pro, |v| {
                v.child(row_hint(
                    "录制会议",
                    MEETING_HINT,
                    dynamic(move || match s.meeting_state.get() {
                        Some(Activity::Mic) => view()
                            .flex_row()
                            .gap(px(10.))
                            .items_center()
                            .child(
                                text(move || {
                                    crate::application::short_clock(s.meeting_elapsed.get())
                                })
                                .text_size(px(13.))
                                .text_color(rgb(t.muted)),
                            )
                            .child(stop_button("停止录制", 28., move || s.stop_meeting())),
                        Some(Activity::Preparing | Activity::Saving) => {
                            view().child(line(s.meeting_status.get(), 12., t.muted))
                        }
                        _ => {
                            let audio_busy = s.lab.recording.get()
                                || s.busy.get().is_some_and(|(_, act)| {
                                    matches!(act, Activity::Mic | Activity::Preparing)
                                });
                            button("开始录制", true, move || {
                                s.start(Page::Transcript, Source::Live)
                            })
                            .h(px(28.))
                            .disabled(audio_busy)
                        }
                    }),
                ))
                .child(row(
                    "区分说话人",
                    action("区分说话人", move || s.tab.set(2))
                        .h(px(26.))
                        .child(dynamic(move || {
                            line(
                                if s.prefs.with(|p| p.diarization_enabled) {
                                    "已开启"
                                } else {
                                    "未开启"
                                },
                                12.,
                                t.muted,
                            )
                        })),
                ))
            })
            .child(dynamic(move || {
                let err = s.meeting_error.get();
                let warn = s.meeting_warning.get();
                let saved = s.meeting_saved_path.get();
                if err.is_empty() && warn.is_empty() && saved.is_none() {
                    return view();
                }
                view()
                    .gap(px(4.))
                    .py(px(6.))
                    .when(!err.is_empty(), |v| v.child(line(err, 12., t.err)))
                    .when(!warn.is_empty(), |v| v.child(line(warn, 12., t.warn)))
                    .when_some(saved, |v, p| {
                        let name = p
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        v.child(line(format!("录音已保存：{name}"), 12., t.muted))
                    })
            }))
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
                        s.spawn_app(async move {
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
                                                s.clear_pending_ask_targets();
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
                                                    crate::i18n::t(&format!(
                                                        "提交后会将文本和指令发送给 {}，可能收费。",
                                                        service
                                                    ))
                                                    .into_owned()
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
        (Page::Models, 1) => body.child(crate::model_list::list(s, pro)),
        (Page::Models, 3) if pro => crate::comparison::panel(s),
        (Page::Models, crate::plugins::TAB) => crate::plugins::panel(s),
        (Page::Models, crate::provider::CUSTOM_TAB) => crate::provider::custom_panel(s, !pro),
        (Page::Models, id) if crate::provider::provider(id).is_some() => {
            crate::provider::panel(s, id, false)
        }
        (Page::Models, _) => crate::services::list(s),
        (Page::Lexicon, 1) => crate::rule_panel::panel(s, s.page.get_untracked() == Page::Dictation),
        (Page::Lexicon, 0) if pro => crate::lexicon_panel::hotwords_tab(s),
        (Page::Lexicon, 2) if pro => crate::lexicon_panel::context_tab(s),
        (Page::Lexicon, _) => crate::lexicon_panel::compact_view(s),
        (Page::History, _) => crate::history::page(s),
        (Page::Developer, _) => crate::developer::page(s, tab),
        (Page::Settings, 0) if pro => body
            .child(crate::startup::panel(s, true))
            .child(crate::settings_ext::data_root_section(s, true))
            .child(
                view()
                    .mt(px(20.))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(line("外观", 12., t.muted))
                    .child(button("恢复默认", false, move || {
                        s.prefs.update(|p| {
                            p.colors = Default::default();
                            p.theme = 0
                        })
                    })),
            )
            .child(mode_switch(s))
            .child(dropdown(s, Picker::UiLocale))
            .child(row_hint(
                "整体色调",
                "跟随系统自动切换，或固定使用浅色/深色界面。",
                select_control(s, &["跟随系统", "亮色调", "暗色调"], |p| &mut p.theme),
            ))
            .child(row_hint(
                "强调色",
                "按钮、选中项、焦点与滑块颜色",
                color_picker(s, "强调色", ColorSetting::Accent, false),
            ))
            .child(row_hint(
                "背景色",
                "使用柔和背景，或自选背景颜色。",
                fitted_segments(
                    &["柔和背景", "自定义"],
                    move || s.prefs.with(|p| (!p.colors.soft) as usize),
                    move |i| s.prefs.update(|p| p.colors.soft = i == 0),
                )
                .max_w(relative(0.74)),
            ))
            .child(when(
                move || !s.prefs.with(|p| p.colors.soft),
                move || {
                    row_hint(
                        "背景基色",
                        "用于主窗口、侧栏与悬浮窗口的基础背景",
                        color_picker(s, "背景基色", ColorSetting::Background, false),
                    )
                },
            ))
            .child(
                view()
                    .label(crate::i18n::t("外观预览").into_owned())
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.))
                    .items_center()
                    .py(px(12.))
                    .child(button("主要操作", true, || {}).h(px(26.)))
                    .child(secondary("次要操作", || {}).h(px(26.)))
                    .child(
                        view()
                            .rounded_full()
                            .h(px(6.))
                            .w(px(96.))
                            .bg(t.strong_bg())
                            .child(
                                view()
                                    .rounded_full()
                                    .h_full()
                                    .w(relative(0.667))
                                    .bg(move || -> AdaptiveColor {
                                        rgb(s.prefs.with(|p| p.colors.accent)).into()
                                    }),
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
            .child(crate::settings_ext::glass_section(s))
            .child(crate::settings_ext::update_section(s, true))
            .child(crate::about::guide(s)),
        (Page::Settings, 1) if pro => body
            .child(crate::cues::panel(s, true))
            .child(crate::lab::panel(s)),
        (Page::Settings, 3) if pro => body.child(crate::shortcuts::overview(s)),
        (Page::Settings, 4) if pro => body.child(crate::history::settings(s, true)),
        (Page::Settings, _) if pro => crate::settings_ext::diagnostics_panel(s),
        (Page::Settings, id) => {
            simple_settings_content(
                s,
                SimpleSettingsTab::from_state(Page::Settings, id)
                    .unwrap_or(SimpleSettingsTab::General),
            )
        }
    }
}

fn simple_settings_content(s: Studio, tab: SimpleSettingsTab) -> View {
    let t = theme();
    let body = view().flex_col();
    match tab {
        SimpleSettingsTab::General | SimpleSettingsTab::Models => body
            .child(dropdown(s, Picker::UiLocale))
            .child(crate::startup::panel(s, false))
            .child(crate::settings_ext::data_root_section(s, false))
            .child(crate::settings_ext::mcp_section(s)),
        SimpleSettingsTab::Appearance => body
            .child(mode_switch(s))
            .child(row_hint(
                "外观色调",
                "跟随系统自动切换，或固定使用浅色/深色界面。",
                select_control(s, &["跟随系统", "浅色", "深色"], |p| &mut p.theme),
            ))
            .child(row(
                "主题色",
                view()
                    .flex_row()
                    .gap(px(8.))
                    .children(ACCENTS.into_iter().enumerate().map(move |(i, c)| {
                        let name = ["品牌蓝", "紫罗兰", "翡翠绿", "暖橙", "玫瑰红"][i];
                        action(name, move || s.prefs.update(|p| p.colors.accent = c))
                            .accessibility_state(move || {
                                let mut st = AccessibilityState::default();
                                st.pressed = Some(if s.prefs.with(|p| p.colors.accent == c) {
                                    Checked::True
                                } else {
                                    Checked::False
                                });
                                st
                            })
                            .rounded_full()
                            .w(px(18.))
                            .h(px(18.))
                            .px(px(0.))
                            .bg(rgb(c))
                            .hover(move |v| v.bg(rgb(c)).scale(1.1))
                            .tooltip(tip(name))
                            .outline(px(2.))
                            .outline_offset(px(2.))
                            .outline_color(move || -> AdaptiveColor {
                                if s.prefs.with(|p| p.colors.accent == c) {
                                    rgb(t.fg).into()
                                } else {
                                    rgba(0).into()
                                }
                            })
                    }))
                    .items_center()
                    .child(color_picker(s, "自定义主题色", ColorSetting::Accent, true).ml(px(4.))),
            )),
        SimpleSettingsTab::Sound => body.child(crate::cues::panel(s, false)),
        SimpleSettingsTab::Update => body.child(crate::settings_ext::update_section(s, false)),
        SimpleSettingsTab::About => crate::about::simple_about_panel(s),
    }
}

pub fn mode_switch(s: Studio) -> View {
    view()
        .child(row_hint(
            "界面模式",
            "简易模式聚焦常用听写、字幕与转写，专业模式展示全部高级能力。",
            fitted_segments(
                &["简易模式", "专业模式"],
                move || s.prefs.with(|p| p.pro as usize),
                move |i| s.prefs.update(|p| p.pro = i == 1),
            )
            .max_w(relative(0.74)),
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
        if page == Page::Transcript
            && tab == 1
            && let Some(act) = s.meeting_state.get()
        {
            return match act {
                Activity::Preparing | Activity::Saving => view()
                    .h(px(height))
                    .items_center()
                    .justify_center()
                    .child(line(s.meeting_status.get(), 13., theme().muted)),
                _ => stop_button("停止录制并转写", height, move || s.stop_meeting()),
            };
        }
        let simple_caption_key = (!pro && page == Page::Captions && tab == 1).then(|| {
            let raw = s.prefs.with(|p| p.caption_key.clone());
            (!raw.trim().is_empty()).then(|| crate::shortcuts::label(&raw))
        }).flatten();
        if let Some(owner) = s.file_busy.get()
            && owner == page
        {
            let align_running = owner == Page::Captions
                && (s.file_job_tab.get() == 7
                    || (!pro
                        && s.file_job_tab.get() == 0
                        && s.script.with(|v| !v.trim().is_empty())));
            let label = if owner == Page::Captions {
                if align_running {
                    "取消对齐"
                } else {
                    "取消生成"
                }
            } else {
                "取消转写"
            };
            return stop_button(label, height, move || s.stop_file());
        }
        if let Some((owner, activity)) = s.busy.get() {
            if owner != page {
                return view();
            }
            let align_running = owner == Page::Captions
                && (s.job_tab.get() == 7
                    || (!pro && s.job_tab.get() == 0 && s.script.with(|v| !v.trim().is_empty())));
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
                Activity::Mic => "结束录音",
                Activity::File if owner == Page::Captions => {
                    if align_running {
                        "取消对齐"
                    } else {
                        "取消生成"
                    }
                }
                Activity::File => "取消转写",
            };
            let btn = stop_button(label, height, move || s.stop());
            return if activity == Activity::Mic && owner == Page::Captions {
                if let Some(hotkey) = simple_caption_key {
                    let color = if dark() { 0xf87171 } else { 0xb91c1c };
                    btn.child(
                        view()
                            .rounded(px(4.))
                            .bg(rgba((color << 8) | 0x22))
                            .px(px(6.))
                            .py(px(1.))
                            .child(
                                text(hotkey)
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(rgb(color)),
                            ),
                    )
                } else {
                    btn
                }
            } else {
                btn
            };
        }
        if page == Page::Assistant && tab < 3 && !s.composing.get() {
            return view();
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
        if primary_requires_asr(page, tab) && s.prefs.with(|p| p.online_asr(usage).is_err()) {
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
        let file_issue = if file { s.media_file_issue(page) } else { None };
        let disabled = (editing
            && (s.imported.recording.with(|r| r.subtitle_file.is_none())
                || s.imported.text.with(String::is_empty)))
            || (align && crate::script::disabled(s))
            || (file && (s.media(page).with(Option::is_none) || file_issue.is_some()))
            || (page == Page::Assistant && tab == 1 && s.command.with(|v| v.trim().is_empty()))
            || (page == Page::Assistant && s.assistant.text.with(|v| v.trim().is_empty()));
        let t = theme();
        let btn = primary_face(action(label, start))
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
                text(crate::i18n::t(label).into_owned())
                    .font_family(FONT)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM),
            )
            .when_some(simple_caption_key, |v, hotkey| {
                let badge_fg = if disabled { t.faint } else { on_accent() };
                v.child(
                    view()
                        .rounded(px(4.))
                        .bg(rgba((badge_fg << 8) | 0x26))
                        .px(px(6.))
                        .py(px(1.))
                        .child(
                            text(hotkey)
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
                                .text_color(rgb(badge_fg)),
                        ),
                )
            });
        if let Some(issue) = file_issue {
            view()
                .flex_col()
                .gap(px(6.))
                .child(line(issue, 12., t.err))
                .child(btn)
        } else {
            btn
        }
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
        .bg(t.surface_bg())
        .flex_col()
        .items_start()
        .justify_between()
        .hover(move |v| v.border_color(rgb(t.edge)).bg(t.hover_bg()))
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
                            v.child(
                                view()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .bg(t.surface_bg())
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .child(
                                        text(key)
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.))
                                            .text_color(rgb(t.muted)),
                                    ),
                            )
                        })
                        .when(i == 3, |v| {
                            v.child(dynamic(move || {
                                if s.interpreting.active.get() {
                                    return view()
                                        .border_1()
                                        .border_color(rgb(blend(t.bg, t.success, 32)))
                                        .rounded(px(4.))
                                        .bg(rgb(blend(t.bg, t.success, 14)))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .child(line("进行中", 11., t.success));
                                }
                                let installed = crate::interpret::installed(s);
                                if !installed {
                                    return view()
                                        .border_1()
                                        .border_color(rgb(t.line))
                                        .rounded(px(4.))
                                        .bg(t.surface_bg())
                                        .px(px(6.))
                                        .py(px(2.))
                                        .child(line("需插件", 11., t.subtle));
                                }
                                view()
                            }))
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
                            "说出内容，翻译后自动输入到当前光标位置。",
                            TRANSLATE,
                        ))
                        .child(card(
                            1,
                            "选区编辑",
                            "选中文本后说出改写、润色或排版指令，即时替换。",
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
                            "随时语音提问，支持联网检索、看屏理解与语音朗读。",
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

fn summary_style(s: Studio) -> View {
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
        let broadcast_mode = computed(move || s.prefs.with(|p| p.broadcast.mode));
        let locked = computed(move || broadcast_mode.get() != 0);
        let guard = move |v: View| {
            view().relative().child(v).child(when(
                move || locked.get(),
                move || {
                    view()
                        .absolute()
                        .inset(px(0.))
                        .child(dynamic(move || {
                            let (label, tip_text) = if broadcast_mode.get() == 2 {
                                (
                                    "请在 OBS（Spout2）中调整字幕位置",
                                    "当前通过 Spout2 输出到 OBS，请在 OBS 画布中调整字幕的位置。",
                                )
                            } else {
                                (
                                    "请在 OBS 中调整字幕位置",
                                    "当前输出到 OBS，请在 OBS 画布中调整字幕的位置。",
                                )
                            };
                            view()
                                .w_full()
                                .h_full()
                                .focusable(true)
                                .role(AccessibilityRole::Button)
                                .label(crate::i18n::t(label).into_owned())
                                .tooltip(tip(tip_text))
                                .on_press(move || s.modal.set(Some((Page::Captions, 6))))
                        }))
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
                    fitted_segments(
                        &["底部", "顶部"],
                        move || s.prefs.with(|p| usize::from(p.style.position == 2)),
                        move |i| {
                            if !locked.get_untracked() {
                                s.prefs.update(|p| p.style.position = i * 2)
                            }
                        },
                    )
                    .max_w(relative(0.74))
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
                    dynamic(move || {
                        let hint = if broadcast_mode.get() == 2 {
                            "当前使用 Spout2 输出，字幕位置请在 OBS 画布中调整，其他样式会自动同步。"
                        } else {
                            "字幕位置请在 OBS 中调整，其他样式会自动同步。"
                        };
                        line(hint, 12., theme().muted).mb(px(8.))
                    })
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
                    tip(
                        "位移动画控制字幕切换和滚动时的移动效果，淡入动画让新出现的文字逐渐显示。",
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
    let (track, value) = slider_parts(name, (min, max, step), reset, read, write, units, format);
    row(
        name,
        view()
            .flex_row()
            .items_center()
            .w(px(256.))
            .max_w(relative(0.74))
            .gap(px(8.))
            .child(track)
            .child(value),
    )
}

pub(crate) fn orb_slider(
    name: &'static str,
    bounds: (i32, i32, i32),
    reset: i32,
    read: impl Fn() -> i32 + 'static,
    write: impl Fn(i32) + Copy + 'static,
) -> View {
    let (track, value) = slider_parts(name, bounds, reset, read, write, 1, |n| format!("{n}%"));
    view()
        .h(px(44.))
        .flex_none()
        .justify_between()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .h(px(20.))
                .child(line(name, 13., theme().fg))
                .child(value),
        )
        .child(view().flex_row().items_center().h(px(20.)).child(track))
}

fn slider_accessibility_value(
    now: i32,
    (min, max): (i32, i32),
    units: i32,
    format: fn(i32) -> String,
) -> nsh_core::AccessibilityValue {
    let scale = units.max(1) as f32;
    let clamped = now.clamp(min, max);
    nsh_core::AccessibilityValue {
        min: Some(min as f32 / scale),
        max: Some(max as f32 / scale),
        now: Some(clamped as f32 / scale),
        text: Some(crate::i18n::t(&format(clamped)).into_owned().into()),
    }
}

fn slider_parts(
    name: &'static str,
    (min, max, step): (i32, i32, i32),
    reset: i32,
    read: impl Fn() -> i32 + 'static,
    write: impl Fn(i32) + Copy + 'static,
    units: i32,
    format: fn(i32) -> String,
) -> (View, AnyElement) {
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
    let track = view()
        .flex_1()
        .min_w(px(0.))
        .relative()
        .h(px(20.))
        .px(px(7.))
        .tooltip(tip("双击恢复默认值"))
        .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
        .justify_center()
        .focusable(true)
        .accessible(true)
        .role(AccessibilityRole::Adjustable)
        .accessibility_orientation(Some(nsh_core::geometry::Axis::Horizontal))
        .accessibility_value(move || {
            Some(slider_accessibility_value(
                current.get(),
                (min, max),
                units,
                format,
            ))
        })
        .accessibility_actions(vec![
            nsh_core::AccessibilityActionDef {
                name: "increment".into(),
                label: None,
            },
            nsh_core::AccessibilityActionDef {
                name: "decrement".into(),
                label: None,
            },
        ])
        .on_accessibility_action(move |action: &str| match action {
            "increment" => set(current.get_untracked() + step),
            "decrement" => set(current.get_untracked() - step),
            _ => {}
        })
        .label(crate::i18n::t(name).into_owned())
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
            view().rounded_full().h(px(4.)).bg(t.strong_bg()).child(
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
        );
    let value = dynamic(move || {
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
            .tooltip(tip("点击输入数值"))
            .child(
                text(move || crate::i18n::t(&format(current.get())).into_owned())
                    .font_family(FONT)
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .text_right(),
            )
            .into_element()
    })
    .into_element();
    (track, value)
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
                    .tooltip(tip(label))
                    .w(px(28.))
                    .h(px(24.))
                    .px(px(0.))
                    .rounded(px(6.))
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
        let bad = move || {
            let raw = code.get();
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return false;
            }
            let parsed = parse_color(trimmed);
            if parsed == Some(current.get()) {
                return false;
            }
            parsed.is_none_or(|c| !key.valid(c))
        };
        let err_msg = move || -> &'static str {
            if parse_color(&code.get()).is_none() {
                "请输入 3 位或 6 位颜色代码，例如 #369 或 #336699。"
            } else if dark() {
                "暗色调需要足够深的背景，这个颜色下文字会看不清。"
            } else {
                "亮色调需要足够浅的背景，这个颜色下文字会看不清。"
            }
        };
        view()
            .flex_col()
            .items_end()
            .gap(px(2.))
            .child(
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
                .border_color(move || -> AdaptiveColor {
                    rgb(if bad() { t.err } else { t.edge }).into()
                })
                .on_blur(commit)
                .on_submit(move |_: &str| commit()),
            )
            .when(!(in_popup && changing_theme), |v| {
                v.child(when(bad, move || line(err_msg(), 11.5, t.err)))
            })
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
        .tooltip(tip(name))
        .w(px(size))
        .h(px(size))
        .px(px(if small { 2. } else { 4. }))
        .py(px(if small { 2. } else { 6. }))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(t.edge))
        .bg(t.surface_bg())
        .shadow(control_shadow())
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
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.overlay_bg())
                .when(t.glass, |v| v.backdrop_blur(px(12.)))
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
                    let popup_bad = move || {
                        let raw = code.get();
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            return false;
                        }
                        let c = candidate.get();
                        if c == Some(current.get()) {
                            return false;
                        }
                        c.is_none_or(|v| !key.valid(v))
                    };
                    v.child(when(
                        popup_bad,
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
                                t.err,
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

fn primary_requires_asr(page: Page, tab: usize) -> bool {
    let editing = page == Page::Captions && tab == 2;
    let meeting = page == Page::Transcript && tab == 1;
    page != Page::Assistant && !editing && !meeting
}

#[cfg(test)]
mod tests {
    use super::{primary_requires_asr, slider_accessibility_value};
    use crate::application::Page;

    #[test]
    fn meeting_recording_primary_button_never_requires_asr_model() {
        assert!(!primary_requires_asr(Page::Transcript, 1));
        assert!(primary_requires_asr(Page::Transcript, 0));
        assert!(primary_requires_asr(Page::Captions, 0));
        assert!(!primary_requires_asr(Page::Captions, 2));
        assert!(!primary_requires_asr(Page::Assistant, 0));
        assert!(primary_requires_asr(Page::Dictation, 0));
    }

    #[test]
    fn slider_accessibility_value_scales_units_and_clamps_range() {
        let pct = slider_accessibility_value(85, (40, 100), 1, |n| format!("{n}%"));
        assert_eq!(pct.min, Some(40.0));
        assert_eq!(pct.max, Some(100.0));
        assert_eq!(pct.now, Some(85.0));
        assert_eq!(pct.text.as_deref(), Some("85%"));

        let font = slider_accessibility_value(26, (15, 60), 10, |v| {
            format!("{:.1}%", v as f32 / 10.)
        });
        assert_eq!(font.min, Some(1.5));
        assert_eq!(font.max, Some(6.0));
        assert_eq!(font.now, Some(2.6));
        assert_eq!(font.text.as_deref(), Some("2.6%"));

        let clamped = slider_accessibility_value(120, (40, 100), 1, |n| format!("{n}%"));
        assert_eq!(clamped.now, Some(100.0));
        assert_eq!(clamped.text.as_deref(), Some("100%"));
    }
}
