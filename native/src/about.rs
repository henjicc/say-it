use super::*;
use application::Recognition;
use std::time::{Duration, Instant};

const PROJECT: &str = "https://github.com/henjicc/say-it";

fn about_info_rows(
    s: Studio,
    info: Signal<String>,
    icon: ElementRef,
    include_update_row: bool,
) -> View {
    let t = theme();
    let open = move |url: &'static str| {
        spawn(async move {
            if !nsh_core::element::open_url(url).await {
                info.try_set("无法打开链接，请检查默认浏览器".into());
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
        .w_full()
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
        .when(include_update_row, |v| {
            v.child(row(
                "软件更新",
                secondary("查看发布页", move || {
                    open("https://github.com/henjicc/say-it/releases")
                }),
            ))
        })
        .child(
            row(
                "诊断信息",
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        action("复制摘要", move || {
                            crate::settings_ext::copy_diagnostic_summary(s, Some(info));
                        })
                        .px(px(8.))
                        .h(px(28.))
                        .child(line("复制摘要", 12.5, t.muted)),
                    )
                    .child(secondary("导出诊断包", move || {
                        crate::settings_ext::export_diagnostic_bundle_dialog(s, false, Some(info));
                    })),
            )
            .tooltip(line(
                "仅包含软硬件配置与性能耗时，不含输入内容、热词或密钥，适合附在 Issue 或邮件中反馈问题。",
                12.,
                t.fg,
            )),
        )
        .child(when(
            move || s.developer.get(),
            move || {
                toggle(
                    "开发者模式",
                    || true,
                    move || {
                        s.developer.set(false);
                        if s.busy
                            .get_untracked()
                            .is_some_and(|v| v.0 == Page::Developer)
                        {
                            s.stop();
                        }
                        s.tools.clear();
                        if s.page.get_untracked() == Page::Developer {
                            s.go(Page::Dictation);
                        }
                        info.set("已关闭开发者模式".into());
                        icon.focus();
                    },
                )
            },
        ))
}

fn tap_developer_icon(s: Studio, last: Stored<Option<(Instant, u8)>>, info: Signal<String>) {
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
            info.set("已开启开发者模式，可在专业模式中查看运行记录".into())
        }
    }
}

pub fn about(s: Studio) -> View {
    let t = theme();
    let info = signal(String::new());
    let last = stored(None::<(Instant, u8)>);
    let icon = element_ref();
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
            action("说吧! 图标", move || tap_developer_icon(s, last, info))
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
        .child(
            line(
                format!("版本 {} · 测试版", crate::settings_ext::app_version()),
                13.,
                t.muted,
            )
            .mt(px(4.)),
        )
        .child(
            view()
                .mt(px(8.))
                .min_h(px(18.))
                .child(dynamic(move || line(info.get(), 12., t.subtle))),
        )
        .child(about_info_rows(s, info, icon, true).mt(px(12.)))
}

/// 平铺嵌入简易模式设置页「关于与引导」的软件信息区块，对齐正式版 v2.2.8+ 内联布局。
pub fn about_info_section(s: Studio) -> View {
    let t = theme();
    let info = signal(String::new());
    let last = stored(None::<(Instant, u8)>);
    let icon = element_ref();
    view()
        .child(group("软件信息").pt(px(22.)).pb(px(6.)))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(14.))
                .py(px(10.))
                .child(
                    action("说吧! 图标", move || tap_developer_icon(s, last, info))
                        .element_ref(&icon)
                        .w(px(44.))
                        .h(px(44.))
                        .px(px(0.))
                        .rounded(px(10.))
                        .child(
                            svg(nsh_core::element::ImageSrc::svg_markup(include_str!(
                                "../../src-tauri/icons/source/icon.svg"
                            )))
                            .flex_none()
                            .w(px(54.7))
                            .h(px(54.7)),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    line("说吧!", 15., t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(line(
                                    format!("版本 {}", crate::settings_ext::app_version()),
                                    12.,
                                    t.muted,
                                ))
                                .child(
                                    view()
                                        .rounded(px(999.))
                                        .bg(rgb(t.hover))
                                        .px(px(6.))
                                        .py(px(1.))
                                        .child(line("测试版", 11., t.muted)),
                                ),
                        )
                        .child(dynamic(move || {
                            let msg = info.get();
                            if msg.is_empty() {
                                view().into_element()
                            } else {
                                line(msg, 12., t.subtle).mt(px(4.)).into_element()
                            }
                        })),
                ),
        )
        .child(about_info_rows(s, info, icon, false))
}

#[derive(Clone, PartialEq)]
struct Check {
    title: &'static str,
    ok: bool,
    detail: String,
}

pub fn observe_environment(s: Studio) {
    if s.preview {
        #[cfg(windows)]
        let missing = std::env::args_os()
            .nth(11)
            .is_some_and(|arg| arg == "noinput");
        #[cfg(not(windows))]
        let missing = false;
        s.mic_status.set(Some(if missing {
            Err("找不到麦克风，请检查输入设备".into())
        } else {
            Ok(())
        }));
        return;
    }
    // 只查询设备配置，不为环境检查打开采集流。切换设备或关闭窗口会取消上一轮结果。
    let focus = computed(move || desk::window_state().is_some_and(|w| w.visible && w.focused));
    let input = computed(move || s.prefs.with(|p| (p.mic.clone(), p.models.clone())));
    let detail = computed(move || s.modal.get() == Some((Page::Settings, 1)));
    effect(move || {
        let _ = focus.get();
        let _ = s.recheck.get();
        let (name, models) = input.get();
        let refresh_models = detail.get();
        s.checking.set(true);
        spawn(async move {
            let result = nsh_core::element::blocking(move || {
                let mic = engine::Device::Input(name).check_input();
                let models = refresh_models.then(|| {
                    engine::Models::detect(&application::Preferences {
                        models,
                        ..Default::default()
                    })
                });
                (mic, models)
            })
            .await;
            s.checking.set(false);
            match result {
                Ok((mic, models)) => {
                    if let Some(models) = models {
                        s.installed.set(models);
                    }
                    s.mic_status.set(Some(mic));
                }
                Err(e) => s.mic_status.set(Some(Err(format!("检查麦克风失败：{e}")))),
            }
        });
    });
}
fn checks(s: Studio, orb_trigger: bool) -> Vec<Check> {
    let (model, device, polish) = s.prefs.with(|p| {
        (
            p.speech_model(Recognition::Dictation),
            p.mic.clone(),
            p.polish,
        )
    });
    let models = s.available();
    let cloud = s.prefs.with(|p| {
        p.execution == crate::application::ExecutionMode::Cloud || p.dictation_route().is_some()
    });
    let route = s.prefs.with(|p| p.online_asr(Recognition::Dictation));
    let ready = match route {
        Ok(Some(_)) => true,
        Ok(None) => models.has(model),
        Err(_) => false,
    };
    let mic = s
        .mic_status
        .get()
        .unwrap_or_else(|| Err("正在检查环境…".into()));
    let key = shortcuts::key_label(s);
    let mut list = vec![
        Check {
            title: "麦克风",
            ok: mic.is_ok(),
            detail: match mic {
                Ok(()) => {
                    if device.is_empty() {
                        "系统默认".into()
                    } else {
                        device
                    }
                }
                Err(e) => e,
            },
        },
        Check {
            title: "语音识别",
            ok: ready,
            detail: if let Ok(Some(m)) = route {
                format!("{} · 云端", m.label)
            } else if let Err(e) = route {
                e.into()
            } else {
                format!(
                    "{} · {}",
                    model.title(Recognition::Dictation),
                    if ready {
                        "模型文件已就绪"
                    } else if s.installed.get().has(model) {
                        "已停用，请在本地模型中启用"
                    } else {
                        "请在本地模型中检查模型目录"
                    }
                )
            },
        },
        Check {
            title: "快捷键",
            ok: orb_trigger || shortcuts::primary(s).is_some(),
            detail: format!(
                "{} · {key}",
                if s.global_key.get() {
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
    if polish && !cloud && !s.prefs.with(|p| p.supports_polish_template()) {
        list.push(Check {
            title: "智能润色",
            ok: false,
            detail: "请切换为场景感知润色或通用润色".into(),
        });
    } else if polish
        && cloud
        && s.prefs.with(|p| {
            p.dictation_service().is_some()
                && !p
                    .polish_templates
                    .current()
                    .prompt
                    .contains(crate::smart_prompt::TEXT_PLACEHOLDER)
        })
    {
        list.push(Check {
            title: "智能润色",
            ok: false,
            detail: "润色模板缺少 {{text}}".into(),
        });
    } else if polish && cloud {
        let service = s
            .prefs
            .with(|p| p.dictation_service().map(application::Service::title));
        list.push(Check {
            title: "智能润色",
            ok: service.is_some(),
            detail: service.unwrap_or_else(|| "未选择在线润色模型".into()),
        });
    } else if polish {
        let ok = s.local_status(None) != engine::Model::Missing;
        list.push(Check {
            title: "智能润色",
            ok,
            detail: if ok {
                s.prefs.with(|p| p.selection.local_polish.label())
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
        "所有关键能力均可用".into()
    } else {
        format!("{pending} 项需要处理")
    }
}
pub fn readiness(s: Studio) -> View {
    let t = theme();
    let pro = s.layout.get() == Layout::Pro;
    if s.mic_status.get().is_none() {
        return view();
    }
    let trigger = s.orb.get();
    #[cfg(windows)]
    let trigger = trigger || s.gestures.get().active();
    let pending = checks(s, trigger).iter().filter(|item| !item.ok).count();
    if pending == 0 {
        if pro {
            return view();
        }
        return view()
            .h(px(24.))
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(view().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(t.success)))
            .child(line("已就绪", 12., t.subtle));
    }
    view()
        .flex_row()
        .items_center()
        .gap(px(if pro { 10. } else { 6. }))
        .min_h(px(if pro { 42. } else { 24. }))
        .when(pro, |v| {
            v.mb(px(8.))
                .px(px(14.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(rgb(t.surface))
        })
        .child(glyph(
            "M22 12A10 10 0 1 1 2 12a10 10 0 1 1 20 0M12 7v6m0 3v1",
            0xd97706,
            if pro { 16. } else { 14. },
        ))
        .child(
            line(
                format!("{pending} 项需要处理"),
                if pro { 13. } else { 12. },
                t.fg,
            )
            .flex_1()
            .min_w(px(0.))
            .truncate(),
        )
        .child(secondary("查看", move || s.modal.set(Some((Page::Settings, 1)))).h(px(26.)))
}

pub fn environment(s: Studio) -> View {
    let t = theme();
    let current = computed(move || checks(s, false));
    let checking = move || s.checking.get();
    view()
        .child(
            view()
                .h(px(42.))
                .flex_row()
                .items_center()
                .justify_between()
                .child(dynamic(move || {
                    line(
                        if checking() {
                            "正在检查环境…".into()
                        } else {
                            current.with(|list| summary(list))
                        },
                        13.,
                        t.muted,
                    )
                }))
                .child(
                    secondary("重新检查", move || {
                        s.recheck.update(|v| *v += 1);
                    })
                    .disabled(checking),
                ),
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
        return view().mt(px(24.)).child(row(
            "使用引导",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(secondary("环境状态", launch))
                .child(secondary("重新运行使用引导", move || {
                    s.modal.set(Some(crate::onboarding::DIALOG))
                })),
        ));
    }
    view()
        .child(group("环境与引导"))
        .child(dynamic(move || {
            if s.mic_status.get().is_none() {
                return view().child(line("正在检查环境…", 13., t.muted));
            }
            let list = checks(s, false);
            let ready = list.iter().all(|item| item.ok);
            let color = if ready { t.success } else { 0xd97706 };
            let detail = if ready {
                "麦克风、快捷键与运行环境均正常".to_owned()
            } else {
                summary(&list)
            };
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
                .child(line(detail, 12., t.muted))
        }))
        .child(row(
            "新手引导",
            secondary("重新运行使用引导", move || {
                s.modal.set(Some(crate::onboarding::DIALOG))
            }),
        ))
}
