use super::*;
use application::Recognition;
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PROJECT: &str = "https://github.com/henjicc/say-it";

pub fn about(s: Studio) -> View {
    let t = theme();
    let info = signal(String::new());
    let last = stored(None::<(Instant, u8)>);
    let icon = element_ref();
    let open = move |url: &'static str| {
        spawn(async move {
            if !nsh_core::element::open_url(url).await {
                info.set("无法打开链接，请检查默认浏览器".into());
            }
        });
    };
    let link = move |label: &'static str, text: &'static str, url: &'static str| {
        row(
            label,
            action(text, move || open(url))
                .mr(px(-8.))
                .px(px(8.))
                .child(line(text, 13., t.accent)),
        )
    };
    view()
        .relative()
        .px(px(24.))
        .pt(px(28.))
        .pb(px(24.))
        .items_center()
        .child(
            tool("关闭", CLOSE, move || s.modal.set(None))
                .absolute()
                .top(px(12.))
                .right(px(12.)),
        )
        .child(
            action("说吧! 图标", move || {
                if s.developer.get_untracked() {
                    return;
                }
                let n = last
                    .get()
                    .filter(|(at, _)| at.elapsed() <= Duration::from_millis(1500))
                    .map_or(1, |(_, n)| n + 1);
                last.replace(Some((Instant::now(), n)));
                match n {
                    1..=2 => info.set(String::new()),
                    3..=6 => info.set(format!("再点 {} 次开启开发者模式", 7 - n)),
                    _ => {
                        last.replace(None);
                        s.developer.set(true);
                        info.set("已开启开发者模式，可在诊断与数据中调试听写".into())
                    }
                }
            })
            .element_ref(&icon)
            .w(px(80.))
            .h(px(80.))
            .px(px(0.))
            .rounded(px(18.))
            .child(
                svg(nsh_core::element::ImageSrc::svg_markup(include_str!(
                    "../../src-tauri/icons/source/icon.svg"
                )))
                .flex_none()
                .w(px(99.4))
                .h(px(99.4)),
            ),
        )
        .child(
            line("说吧!", 20., t.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(16.)),
        )
        .child(line(format!("版本 {VERSION} · 测试版"), 13., t.muted).mt(px(4.)))
        .child(
            view()
                .mt(px(8.))
                .min_h(px(18.))
                .child(dynamic(move || line(info.get(), 12., t.subtle))),
        )
        .child(
            view()
                .w_full()
                .mt(px(12.))
                .child(link(
                    "作者",
                    "痕继痕迹",
                    "https://space.bilibili.com/39337803",
                ))
                .child(link("GitHub", "henjicc/say-it", PROJECT))
                .child(link(
                    "开源协议",
                    "GPL-3.0",
                    "https://github.com/henjicc/say-it/blob/main/LICENSE",
                ))
                .child(row(
                    "软件更新",
                    secondary("查看发布页", move || {
                        open("https://github.com/henjicc/say-it/releases")
                    }),
                ))
                .child(when(
                    move || s.developer.get(),
                    move || {
                        toggle(
                            "开发者模式",
                            || true,
                            move || {
                                s.developer.set(false);
                                info.set("已关闭开发者模式".into());
                                icon.focus();
                            },
                        )
                    },
                )),
        )
}

#[derive(Clone, PartialEq)]
struct Check {
    title: &'static str,
    ok: bool,
    detail: String,
}

fn checks(s: Studio) -> Vec<Check> {
    let p = s.prefs.get_untracked();
    let models = s.available.get_untracked();
    let model = p.speech_model(Recognition::Dictation);
    let ready = models.has(model);
    let mic = if s.preview {
        Ok(())
    } else {
        engine::Device::selected(&p, Page::Dictation).check_input()
    };
    let key = shortcuts::key_label(s);
    let mut list = vec![
        Check {
            title: "麦克风",
            ok: mic.is_ok(),
            detail: match mic {
                Ok(()) => {
                    if p.mic.is_empty() {
                        "系统默认".into()
                    } else {
                        p.mic
                    }
                }
                Err(e) => e,
            },
        },
        Check {
            title: "语音识别",
            ok: ready,
            detail: format!(
                "{} · {}",
                model.title(Recognition::Dictation),
                if ready {
                    "模型文件已就绪"
                } else {
                    "请在本地模型中检查模型目录"
                }
            ),
        },
        Check {
            title: "快捷键",
            ok: shortcuts::primary(s).is_some(),
            detail: format!(
                "{} · {key}",
                if s.global_key.get_untracked() {
                    "全局听写"
                } else {
                    "应用内听写"
                }
            ),
        },
        Check {
            title: "偏好设置",
            ok: s.preview || s.can_save,
            detail: if s.preview || s.can_save {
                "使用测试版独立数据目录"
            } else {
                "偏好读取失败，已暂停自动保存"
            }
            .into(),
        },
    ];
    if p.polish {
        let ok = models.polish != engine::Model::Missing;
        list.push(Check {
            title: "智能润色",
            ok,
            detail: if ok {
                "SayIt Polish · 4B"
            } else {
                "缺少本地润色模型"
            }
            .into(),
        });
    }
    list
}
fn summary(list: &[Check]) -> String {
    let pending = list.iter().filter(|v| !v.ok).count();
    if pending == 0 {
        "所有检查项均可用".into()
    } else {
        format!("{pending} 项需要处理")
    }
}
pub fn environment(s: Studio) -> View {
    let t = theme();
    let current = signal(checks(s));
    view()
        .child(
            view()
                .h(px(42.))
                .flex_row()
                .items_center()
                .justify_between()
                .child(dynamic(move || {
                    line(current.with(|list| summary(list)), 13., t.muted)
                }))
                .child(secondary("重新检查", move || {
                    s.available
                        .set(engine::Models::detect(&s.prefs.get_untracked()));
                    current.set(checks(s))
                })),
        )
        .child(dynamic(move || {
            view().children(current.get().into_iter().map(move |item| {
                let (color, path, state) = if item.ok {
                    (
                        t.success,
                        "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M8 12l3 3 5-6",
                        "可用",
                    )
                } else {
                    (
                        0xd97706,
                        "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M12 7v6m0 3v1",
                        "待处理",
                    )
                };
                view()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .py(px(12.))
                    .flex_row()
                    .gap(px(12.))
                    .child(view().pt(px(2.)).child(glyph(path, color, 16.)))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(4.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(line(item.title, 13., t.fg))
                                    .child(line(state, 12., t.muted)),
                            )
                            .child(line(item.detail, 12., t.muted)),
                    )
            }))
        }))
}
pub fn guide(s: Studio, pro: bool) -> View {
    let t = theme();
    let launch = move || s.modal.set(Some((Page::Settings, 1)));
    if pro {
        return view()
            .mt(px(32.))
            .child(row("使用引导", secondary("环境状态", launch)));
    }
    view()
        .child(group("环境与引导"))
        .child(dynamic(move || {
            let _ = s.modal.get();
            let list = checks(s);
            let ready = list.iter().all(|item| item.ok);
            let color = if ready { t.success } else { 0xd97706 };
            view()
                .child(row(
                    "运行环境状态",
                    view()
                        .flex_row()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            view()
                                .bg(rgba((color << 8) | 0x22))
                                .rounded(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .child(line(if ready { "全部可用" } else { "待处理" }, 11., color)),
                        )
                        .child(secondary("查看详情", launch)),
                ))
                .child(line(summary(&list), 12., t.muted))
        }))
        .child(group("软件信息"))
        .child(row(
            &format!("说吧! v{VERSION}"),
            secondary("关于说吧!", move || {
                s.modal.set(Some((Page::Settings, 0)))
            }),
        ))
}
pub fn diagnostics(s: Studio) -> View {
    let t = theme();
    let doc = s.document(Page::Dictation);
    view()
        .child(group("诊断日志"))
        .child(row(
            "运行环境状态",
            secondary("查看详情", move || {
                s.modal.set(Some((Page::Settings, 1)))
            }),
        ))
        .child(
            row(
                "导出诊断包",
                secondary("导出诊断包", move || {
                    let mut report = format!(
                        "SayIt NSH {VERSION}\n{} {}\n",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    );
                    for item in checks(s) {
                        report.push_str(&format!(
                            "{} · {}\n",
                            item.title,
                            if item.ok { "可用" } else { "待处理" }
                        ));
                    }
                    s.save_text("say-it-diagnostics.txt".into(), report);
                }),
            )
            .tooltip(line(
                "仅包含测试版版本、系统类型和环境检查状态，不包含录音、正文和配置内容。",
                12.,
                t.fg,
            )),
        )
        .child(when(
            move || s.developer.get(),
            move || {
                view()
                    .child(group("语音输入调试"))
                    .child(dynamic(move || {
                        let busy = s.busy.get();
                        let recording = busy == Some((Page::Dictation, Activity::Mic));
                        row(
                            "手动语音输入",
                            if recording {
                                stop_button("停止听写", 28., move || s.stop())
                            } else {
                                button("手动开始", true, move || {
                                    s.start(Page::Dictation, engine::Source::Live)
                                })
                                .disabled(busy.is_some())
                            },
                        )
                    }))
                    .child(dynamic(move || line(s.status.get(), 12., t.muted)))
                    .child(
                        editor(
                            "最近识别",
                            "最近一次识别的完整文本会显示在这里",
                            84.,
                            move || doc.text.get(),
                            |_| {},
                        )
                        .readonly(true)
                        .mt(px(12.)),
                    )
            },
        ))
}
