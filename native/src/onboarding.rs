use crate::{
    application::{ExecutionMode, Layout, Page, Polish, Recognition, SpeechModel},
    demo,
    engine::{Model, Task},
    model_list,
    packs::Pack,
    picker::{Picker, dropdown},
    shortcuts,
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

const STEPS: [&str; 7] = ["欢迎", "准备", "模式", "方案", "偏好", "快捷键", "智能助手"];
pub const DIALOG: (Page, usize) = (Page::Settings, 4);

#[derive(Clone, Copy)]
struct Guide {
    s: Studio,
    nested: Studio,
    assistant: Studio,
    step: Signal<usize>,
    full: Signal<bool>,
    speech: Signal<SpeechModel>,
    polish: Signal<Polish>,
    hybrid: Signal<bool>,
    context: Signal<String>,
    level: Signal<usize>,
}

fn title(heading: &str, detail: &str) -> View {
    let t = theme();
    view()
        .items_center()
        .gap(px(6.))
        .mb(px(24.))
        .child(line(heading, 22., t.fg).font_weight(FontWeight::SEMIBOLD))
        .child(line(detail, 13., t.muted))
}
fn card() -> View {
    let t = theme();
    view()
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.surface))
        .rounded(px(9.))
        .p(px(16.))
}
fn columns(s: Studio) -> View {
    view()
        .gap(px(16.))
        .when(s.width.get_untracked() >= 755., |v| v.flex_row())
}
fn cell(s: Studio) -> View {
    view().when(s.width.get_untracked() >= 755., |v| {
        v.flex_1().min_w(px(0.))
    })
}
fn choice(
    s: Studio,
    name: &'static str,
    selected: impl Fn() -> bool + 'static,
    click: impl Fn() + 'static,
) -> View {
    let t = theme();
    let selected = computed(selected);
    cell(s)
        .p(px(18.))
        .gap(px(10.))
        .rounded(px(9.))
        .border_1()
        .border_color(move || rgb(if selected.get() { t.accent } else { t.line }))
        .bg(move || {
            rgb(if selected.get() {
                blend(t.surface, t.accent, 4)
            } else {
                t.surface
            })
        })
        .transition_colors()
        .duration(duration(160.))
        .hover(move |v| v.border_color(rgb(t.accent)))
        .role(AccessibilityRole::Button)
        .focusable(true)
        .cursor_pointer()
        .focus_visible(move |v| {
            v.outline(px(1.5))
                .outline_color(rgb(t.accent))
                .outline_offset(px(2.))
        })
        .label(name.to_owned())
        .on_press(click)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(line(name, 15., t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(
                    view()
                        .w(px(15.))
                        .h(px(15.))
                        .rounded_full()
                        .border_1()
                        .items_center()
                        .justify_center()
                        .border_color(move || rgb(if selected.get() { t.accent } else { t.edge }))
                        .bg(move || rgb(if selected.get() { t.accent } else { t.surface }))
                        .child(when(
                            move || selected.get(),
                            move || view().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(t.surface)),
                        )),
                ),
        )
}

fn welcome(s: Studio) -> View {
    let t = theme();
    view()
        .gap(px(36.))
        .child(
            view()
                .items_center()
                .gap(px(10.))
                .child(app_mark().w(px(48.)).h(px(48.)).rounded(px(12.)).mb(px(4.)))
                .child(line("你好，欢迎使用说吧!", 26., t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(line("开口输入文字，随时记录和整理", 14., t.muted)),
        )
        .child(
            columns(s)
                .gap(px(32.))
                .pt(px(32.))
                .px(px(8.))
                .border_t_1()
                .border_color(rgb(t.line))
                .children(
                    [
                        ("独家本地润色", "内置 SayIt-Polish 免费离线，去口误、补标点"),
                        ("实时字幕", "边说边出字，显示双语字幕，录音也能转成文字"),
                        ("智能助手", "翻译、编辑、问答，可接入兼容 OpenAI 的云端模型"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(move |(i, (name, detail))| {
                        cell(s)
                            .gap(px(6.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(line(format!("0{}", i + 1), 11., t.faint))
                                    .child(
                                        line(name, 14.5, t.fg).font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(line(detail, 13., t.muted))
                    }),
                ),
        )
}
impl Guide {
    fn prepare(self) -> View {
        let s = self.s;
        let t = theme();
        let listen = signal(false);
        view()
            .child(title(
                "收音与目录准备",
                "先确认麦克风正常收音，并检查模型文件的位置",
            ))
            .child(
                columns(s)
                    .child(
                        cell(s).child(card().child(dropdown(s, Picker::Microphone)).child(
                            dynamic(move || {
                                if listen.get() && self.step.get() == 1 {
                                    view().child(crate::cues::meter(s)).child(button(
                                        "停止收音测试",
                                        false,
                                        move || listen.set(false),
                                    ))
                                } else {
                                    view().items_start().child(
                                        secondary("测试收音", move || listen.set(true))
                                            .disabled(move || s.busy.get().is_some()),
                                    )
                                }
                            }),
                        )),
                    )
                    .child(
                        cell(s).child(
                            card()
                                .gap(px(10.))
                                .child(row(
                                    "模型目录",
                                    secondary("更改", move || {
                                        self.nested.modal.set(Some((Page::Models, 1)))
                                    }),
                                ))
                                .child(dynamic(move || {
                                    line(
                                        if s.preview {
                                            "本地模型目录".into()
                                        } else {
                                            s.prefs.with(|p| {
                                                crate::engine::model_root(p).display().to_string()
                                            })
                                        },
                                        12.,
                                        t.muted,
                                    )
                                    .truncate()
                                })),
                        ),
                    ),
            )
    }

    fn mode(self) -> View {
        let s = self.s;
        let t = theme();
        view()
            .child(title("选择使用方式", "后续可在设置中进行更细致的调整"))
            .child(
                columns(s).children(
                    [
                        (
                            "离线模式",
                            "独家本地模型，电脑直跑",
                            "LOCAL",
                            "独家本地润色，免费不限时长",
                            "隐私留在本机，断网也能用",
                            "首次使用需下载模型文件",
                        ),
                        (
                            "自由组合",
                            "本地与云端按需混搭",
                            "HYBRID",
                            "本地识别，手动提交给云端处理",
                            "翻译、编辑与问答可分别选模型",
                            "需填入第三方服务商 API Key，可能收费",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(move |(i, (name, sub, key, one, two, note))| {
                        choice(
                            s,
                            name,
                            move || self.hybrid.get() == (i == 1),
                            move || self.hybrid.set(i == 1),
                        )
                        .child(line(sub, 12., t.muted))
                        .child(line(key, 11., t.faint))
                        .children([one, two].map(|label| {
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(glyph(CHECK, t.success, 14.))
                                .child(line(label, 13., t.fg))
                        }))
                        .child(
                            view()
                                .mt(px(10.))
                                .pt(px(14.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .child(line(note, 12., t.muted)),
                        )
                    }),
                ),
            )
    }
    fn required(self) -> Vec<Pack> {
        let mut packs = vec![Pack::Speech(self.speech.get())];
        if self.full.get() {
            packs.push(Pack::Text(self.polish.get()))
        } else {
            packs.push(Pack::Punctuation)
        }
        packs
    }
    fn ready(self) -> bool {
        let models = self.s.available.get();
        self.required().into_iter().all(|pack| match pack {
            Pack::Text(model) => models.local(model) != Model::Missing,
            _ => pack.status(models) == Model::Current,
        })
    }
    fn plan(self) -> View {
        let s = self.s;
        let current = computed(move || s.downloads.progress.get().map(|v| v.pack));
        let t = theme();
        view()
            .child(dynamic(move || {
                title(
                    if self.hybrid.get() {
                        "选择组合方案"
                    } else {
                        "选择离线方案"
                    },
                    "选择本机识别与整理模型",
                )
            }))
            .child(
                columns(s)
                    .child(
                        choice(
                            s,
                            "轻量极速",
                            move || !self.full.get(),
                            move || self.full.set(false),
                        )
                        .child(line("纯 CPU 流畅运行，不挑电脑", 13., t.muted))
                        .child(line(
                            "语音识别 + 中英自动标点",
                            13.,
                            t.muted,
                        )),
                    )
                    .child(
                        choice(
                            s,
                            "全能本地",
                            move || self.full.get(),
                            move || self.full.set(true),
                        )
                        .child(line(
                            "SayIt-Polish 去口误、补标点、纠错和分段",
                            13.,
                            t.muted,
                        ))
                        .child(segments(
                            &["1.7B", "4B", "9B"],
                            move || self.polish.get() as usize,
                            move |i| {
                                self.full.set(true);
                                self.polish.set(Polish::ALL[i])
                            },
                        )),
                    ),
            )
            .child(row(
                "听写底座",
                view().w(px(342.)).max_w(relative(0.77)).child(segments(
                    &["Paraformer", "SenseVoice", "Fun-ASR"],
                    move || self.speech.get() as usize,
                    move |i| self.speech.set(SpeechModel::ALL[i]),
                )),
            ))
            .child(
                view()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .mt(px(8.))
                    .child(row(
                        "一键下载并自动配置",
                        dynamic(move || {
                            let models = s.available.get();
                            let needed = self
                                .required()
                                .into_iter()
                                .filter(|p| p.status(models) != Model::Current)
                                .collect::<Vec<_>>();
                            let nothing = needed.is_empty();
                            button(
                                if nothing { "已下载" } else { "开始下载" },
                                true,
                                move || s.downloads.download(&needed),
                            )
                            .disabled(move || nothing || s.downloads.progress.get().is_some())
                        }),
                    )),
            )
            .child(dynamic(move || {
                let mut packs = self.required();
                for pack in current.get().into_iter().chain(s.downloads.queued.get()) {
                    if !packs.contains(&pack) {
                        packs.push(pack)
                    }
                }
                view().children(packs.into_iter().map(|p| model_list::item(s, p)))
            }))
            .child(when(
                move || self.hybrid.get(),
                move || {
                    view()
                        .child(group("手动处理"))
                        .child(row(
                            "大模型服务",
                            secondary("添加服务", move || {
                                self.nested.modal.set(Some((Page::Models, 0)))
                            }),
                        ))
                        .child(dropdown(s, Picker::Usage(Task::Polish)))
                },
            ))
    }
    fn preferences(self) -> View {
        let t = theme();
        view().child(title("偏好与隐私","确认个人背景与润色习惯，全部可随时在设置中修改"))
            .child(view().max_w(px(592.)).w_full()
                .when(self.full.get_untracked(),|v|v.child(row("润色程度",view().w(px(180.)).child(segments(&["轻","中","高"],move||[1,0,2][self.level.get()],move|i|self.level.set([1,0,2][i]))))))
                .child(view().flex_row().flex_wrap().items_center().justify_between().mb(px(8.))
                    .child(line("个人背景（选填）",13.,t.fg))
                    .child(view().flex_row().flex_wrap().gap(px(4.)).children([
                        ("软件开发","我从事软件开发，平时常聊代码、架构、Git 与主流开发框架，表达希望简洁准确。"),
                        ("产品 / 运营","我从事产品与运营工作，常聊需求文档、数据分析、排期与用户增长，输出希望条理清晰。"),
                        ("内容创作","我从事视频与图文内容创作，平时常写口播稿、剪辑笔记与选题策划，保留自然口吻。")
                    ].map(move|(name,content)|secondary(name,move||self.context.set(content.into())).h(px(22.))))))
                .child(editor("个人背景","写一两句你的职业、常用工具或口吻偏好（留空也可直接下一步）",64.,move||self.context.get(),move|v|self.context.set(v.into()))))
            .items_center()
    }
    fn page(self, i: usize) -> View {
        let s = self.s;
        match i {
            0 => welcome(s),
            1 => self.prepare(),
            2 => self.mode(),
            3 => self.plan(),
            4 => self.preferences(),
            5 => view()
                .child(
                    title(
                        "设置你的唤起快捷键",
                        &format!(
                            "默认单击 {} 即可开始说话，也可随时录成其他键。",
                            shortcuts::guide_key(
                                &crate::application::Shortcuts::default().0[0].key
                            )
                        ),
                    )
                    .mb(px(16.)),
                )
                .child(demo::trigger_guide(s))
                .child(shortcuts::guide(s).mt(px(16.))),
            _ => view()
                .child(title("智能助手", "说出问题，用选择的模型回答"))
                .child(demo::assistant(self.nested, 2))
                .child(row(
                    "大模型服务",
                    secondary("添加服务", move || {
                        self.nested.modal.set(Some((Page::Models, 0)))
                    }),
                ))
                .child(dropdown(self.assistant, Picker::Usage(Task::Ask)))
                .child(shortcuts::assistant_row(self.assistant, 2, "快捷键"))
                .child(line(
                    "仅在手动提交时发送文本，服务商可能收费。",
                    12.,
                    theme().muted,
                )),
        }
    }
    fn finish(self, enable: bool) {
        let s = self.s;
        let mut p = s.prefs.get_untracked();
        if enable || p.needs_setup {
            if !s.can_save {
                s.message.set("无法保存偏好，请先检查本地配置".into());
                return;
            }
            if enable {
                let draft = self.assistant.prefs.get_untracked();
                let key = Task::Ask.usage();
                if draft.service(Task::Ask).is_none() {
                    return;
                }
                p.selection.routes.insert(
                    key.to_owned(),
                    draft.route(Task::Ask).expect("已选择助手模型").to_owned(),
                );
                p.assistant_keys[2] = draft.assistant_keys[2].clone();
            }
            p.needs_setup = false;
            if let Err(e) = crate::settings::save(&p) {
                s.message.set(e);
                return;
            }
            s.prefs.set(p);
        }
        s.modal.set(None)
    }
    fn next(self) {
        let s = self.s;
        let step = self.step.get_untracked();
        match step {
            2 => {
                if s.mode_locked() {
                    s.message.set("请先结束当前任务".into());
                    return;
                }
                let mode = if self.hybrid.get_untracked() {
                    ExecutionMode::Custom
                } else {
                    ExecutionMode::Local
                };
                s.switch_execution(mode);
                let p = s.prefs.get_untracked();
                if !p.needs_setup
                    || p.selection
                        .recognition
                        .contains_key(&Recognition::Dictation)
                {
                    self.speech.set(p.speech_model(Recognition::Dictation));
                }
                self.polish.set(p.selection.local_polish);
            }
            3 => s.prefs.update(|p| {
                p.selection
                    .recognition
                    .insert(Recognition::Dictation, self.speech.get_untracked());
                p.polish = self.full.get_untracked();
                if p.polish {
                    p.selection.local_polish = self.polish.get_untracked()
                } else {
                    p.disable_punctuation = false
                }
            }),
            4 => s.prefs.update(|p| {
                if self.full.get_untracked() {
                    p.level = self.level.get_untracked()
                }
                p.context = self.context.get_untracked().trim().into();
            }),
            5 if !self.hybrid.get_untracked() => {
                self.finish(false);
                return;
            }
            6 => {
                self.finish(true);
                return;
            }
            _ => {}
        }
        self.step.set(step + 1);
    }
    fn panes(self, h: Signal<f32>) -> AnyElement {
        let step = self.step;
        let last = stored(step.get_untracked());
        let visible = signal(vec![last.get()]);
        effect(move || {
            let next = step.get();
            let from = last.replace(next);
            if from == next || reduce_motion() {
                visible.set(vec![next]);
                return;
            }
            visible.set(vec![from, next]);
            // 切换时取消上一步的计时，快速前进再返回时沿用仍在场的面板。
            spawn(async move {
                timer(std::time::Duration::from_millis(380)).await;
                visible.set(vec![next]);
            });
        });
        each(
            visible,
            |i| *i,
            move |item, _| {
                let i = item.get_untracked();
                let from = visible.with_untracked(|v| v[0]);
                let start = if from == i {
                    0.
                } else if from < i {
                    48.
                } else {
                    -48.
                };
                let x = animated_value(start);
                let opacity = animated_value(if from == i { 1. } else { 0. });
                effect(move || {
                    let active = step.get();
                    let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
                    let ms = duration(if active == i { 380. } else { 340. });
                    let exit = if active > i { -48. } else { 48. };
                    let _ = x.timing(if active == i { 0. } else { exit }, ms, ease);
                    let _ = opacity.timing(if active == i { 1. } else { 0. }, ms, ease);
                });
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgb(theme().bg))
                    .pointer_events(move || {
                        if step.get() == i {
                            nsh_core::PointerEvents::Auto
                        } else {
                            nsh_core::PointerEvents::None
                        }
                    })
                    .bind_translate_x(&x)
                    .bind_opacity(&opacity)
                    .child(scroll_fade(
                        self.s.preview,
                        view()
                            .w_full()
                            .min_h(move || Length::from(px(h.get())))
                            .when(i <= 1, |v| v.justify_center())
                            .px(px(4.))
                            .py(px(8.))
                            .child(self.page(i)),
                    ))
            },
        )
    }
    fn footer(self, compact: bool) -> View {
        let s = self.s;
        let t = theme();
        let step = self.step;
        let missing = computed(move || step.get() == 3 && !self.ready());
        let dots = || {
            view()
                .flex_row()
                .items_center()
                .children(STEPS.into_iter().enumerate().map(move |(i, label)| {
                    action(label, move || {
                        if i < step.get_untracked() {
                            s.recording_key.set(None);
                            step.set(i)
                        }
                    })
                    .px(px(4.))
                    .h(px(20.))
                    .disabled(move || i > step.get())
                    .disabled_style(|v| v.opacity(1.))
                    .tooltip(line(label, 12., t.fg))
                    .child(
                        view()
                            .h(px(6.))
                            .rounded_full()
                            .w(move || Length::from(px(if i == step.get() { 28. } else { 8. })))
                            .bg(move || rgb(if i <= step.get() { t.accent } else { t.edge }))
                            .opacity(move || if i < step.get() { 0.45_f32 } else { 1. })
                            .transition()
                            .duration(duration(300.)),
                    )
                }))
        };
        view()
            .pt(px(20.))
            .gap(px(8.))
            .when(compact, |v| v.child(view().items_center().child(dots())))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .child(
                        view()
                            .when(!compact, |v| v.flex_1())
                            .items_start()
                            .child(when(
                                move || step.get() > 0,
                                move || {
                                    button("← 上一步", false, move || {
                                        s.recording_key.set(None);
                                        step.update(|i| *i = i.saturating_sub(1))
                                    })
                                },
                            )),
                    )
                    .when(!compact, |v| v.child(dots()))
                    .child(
                        view()
                            .flex_1()
                            .flex_row()
                            .justify_end()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(when(
                                move || missing.get(),
                                move || {
                                    button("跳过下载", false, move || self.next())
                                        .disabled(move || s.downloads.progress.get().is_some())
                                },
                            ))
                            .child(when(
                                move || step.get() == 6,
                                move || button("暂不启用", false, move || self.finish(false)),
                            ))
                            .child(dynamic(move || {
                                let finish = step.get() == 6;
                                button(
                                    if step.get() == 5 && !self.hybrid.get() {
                                        "开始使用"
                                    } else if finish {
                                        "启用并开始使用"
                                    } else {
                                        "下一步 →"
                                    },
                                    true,
                                    move || self.next(),
                                )
                                .h(px(36.))
                                .px(px(if compact { 10. } else { 20. }))
                                .disabled(move || {
                                    missing.get()
                                        || s.recording_key.get().is_some()
                                        || (finish
                                            && self
                                                .assistant
                                                .prefs
                                                .with(|p| p.service(Task::Ask).is_none()))
                                })
                            })),
                    ),
            )
    }
}
pub fn show(s: Studio) -> AnyElement {
    let t = theme();
    let p = s.prefs.get_untracked();
    let required = p.needs_setup;
    let step = signal(0usize);
    #[cfg(windows)]
    if s.preview {
        let arg = std::env::args().nth(11).unwrap_or_default();
        if arg == "guideslide" {
            spawn(async move {
                timer(std::time::Duration::from_millis(400)).await;
                step.set(1);
            });
        } else if let Some(n) = arg
            .strip_prefix("guide")
            .and_then(|s| s.parse::<usize>().ok())
        {
            step.set(n.min(STEPS.len() - 1))
        }
    }
    // 子弹窗和演示独立于设置页的导航，设备、偏好和下载任务与主窗口共用。
    let mut nested = s;
    nested.modal = signal(None);
    nested.tab = signal(0);
    nested.layout = signal(Layout::Pro);
    // “暂不启用”不提交问答的模型和快捷键。新增服务仍由独立的保存按钮管理。
    let mut assistant = s;
    assistant.prefs = signal(p.clone());
    effect(move || {
        if step.get() == 6 {
            assistant.prefs.set(s.prefs.get_untracked())
        }
    });
    let services = computed(move || s.prefs.with(|p| p.services.clone()));
    effect(move || {
        let items = services.get();
        assistant.prefs.update(|p| p.services = items)
    });
    let g = Guide {
        s,
        nested,
        assistant,
        step,
        full: signal(p.polish),
        speech: signal(
            if required
                && !p
                    .selection
                    .recognition
                    .contains_key(&Recognition::Dictation)
            {
                SpeechModel::FunAsr
            } else {
                p.speech_model(Recognition::Dictation)
            },
        ),
        polish: signal(p.selection.local_polish),
        hybrid: signal(
            p.execution != ExecutionMode::Local && (!p.needs_setup || !p.services.is_empty()),
        ),
        context: signal(p.context),
        level: signal(p.level),
    };
    let compact = computed(move || s.width.get() < 552.);
    let narrow = computed(move || s.width.get() < 755.);
    let close = move || {
        if s.recording_key.get_untracked().is_some() {
            s.recording_key.set(None)
        } else if g.nested.modal.get_untracked().is_some() {
            g.nested.modal.set(None)
        } else if !required {
            s.modal.set(None)
        }
    };
    let h = signal(0.);
    overlay()
        .absolute()
        .inset(px(0.))
        .top(px(if cfg!(windows) { 42. } else { 0. }))
        .bg(rgb(t.bg))
        .on_cancel(close)
        .closing(move || s.modal.get().is_none())
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .h(px(if cfg!(target_os = "macos") {
                    40.
                } else if required {
                    0.
                } else {
                    36.
                }))
                .px(px(24.))
                .when(!required, |v| v.child(button("关闭", false, close))),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .px(px(24.))
                .pt(px(4.))
                .pb(px(24.))
                .items_center()
                .justify_center()
                .child(
                    view()
                        .h_full()
                        .max_h(px(580.))
                        .w_full()
                        .max_w(px(760.))
                        .flex_col()
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.))
                                .overflow_hidden()
                                .on_layout(move |b: &Bounds<Points>| h.set(b.size.height.0))
                                .child(dynamic(move || {
                                    let _ = narrow.get();
                                    g.panes(h)
                                })),
                        )
                        .child(dynamic(move || {
                            let message = s.message.get();
                            view().when(!message.is_empty(), |v| {
                                v.child(line(message, 12., t.muted).truncate())
                            })
                        }))
                        .child(dynamic(move || g.footer(compact.get()))),
                ),
        )
        .child(crate::workspace::dialog(g.nested))
        .into_element()
}
