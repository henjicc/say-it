use super::*;
use application::Recognition;
use std::time::{Duration, Instant};

const PROJECT: &str = "https://github.com/henjicc/say-it";

/// 独立的「回退到旧版」设置行，方便设置页调整布局时直接迁移位置。
pub fn rollback_legacy_row(s: Studio) -> View {
    if !crate::identity::UPDATER_INSTALL_SUPPORTED
        || crate::identity::legacy_rollback_asset().is_none()
    {
        return view();
    }
    row(
        "回退到旧版",
        dynamic(move || {
            let blocked = crate::settings_ext::rollback_blocked(s);
            secondary(
                &format!("回退到 v{}", crate::identity::LEGACY_ROLLBACK_VERSION),
                move || {
                    crate::settings_ext::open_rollback_legacy_dialog(s);
                },
            )
            .disabled(blocked)
            .when(blocked, |v| {
                v.tooltip(tip("任务进行中、正在下载更新、迁移或重置数据时暂不可回退"))
            })
        }),
    )
}

fn about_info_rows(
    s: Studio,
    info: Signal<String>,
    icon: ElementRef,
    include_update_row: bool,
) -> View {
    let t = theme();
    let open = move |url: &'static str| {
        s.spawn_app(async move {
            if !nsh_core::element::open_url(url).await {
                let _ = info.try_set("无法打开链接，请检查默认浏览器".into());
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
            v.child(
                view()
                    .child(row(
                        "软件更新",
                        dynamic(move || {
                            let installed = s.installed.get();
                            let snap = s.update_check.get();
                            let (model_n, plugin_n, app_n) = s.prefs.with(|p| {
                                let m = s.downloads.visible_update_count(p, installed);
                                let pl = s.plugins.update_count(p);
                                let app = usize::from(snap.available.as_ref().is_some_and(|rel| {
                                    p.updater.ignored_app_version != rel.version
                                        || snap.downloading
                                        || snap.ready_path.is_some()
                                }));
                                (m, pl, app)
                            });
                            let count = model_n + plugin_n + app_n;
                            if snap.checking {
                                secondary("检查中…", || {}).disabled(true)
                            } else if count > 0 {
                                button(&format!("查看 {count} 项更新"), true, move || {
                                    s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
                                })
                            } else {
                                secondary("检查更新", move || {
                                    crate::settings_ext::check_updates_now(s, true);
                                })
                            }
                        }),
                    ))
                    .child(dynamic(move || {
                        let snap = s.update_check.get();
                        let installed = s.installed.get();
                        let count = s.prefs.with(|p| {
                            s.downloads.visible_update_count(p, installed)
                                + s.plugins.update_count(p)
                                + usize::from(snap.available.as_ref().is_some_and(|rel| {
                                    p.updater.ignored_app_version != rel.version
                                        || snap.downloading
                                        || snap.ready_path.is_some()
                                }))
                        });
                        if !snap.error.is_empty() {
                            line(snap.error, 12., t.err).pb(px(6.)).into_element()
                        } else if snap.checked && count == 0 {
                            line("全部已是最新版本", 12., t.subtle)
                                .pb(px(6.))
                                .into_element()
                        } else {
                            view().into_element()
                        }
                    })),
            )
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
            .tooltip(tip("仅包含软硬件配置与性能耗时，不含输入内容、热词或密钥，适合附在 Issue 或邮件中反馈问题。")),
        )
        .child(rollback_legacy_row(s))
        .child(when(
            move || !cfg!(debug_assertions) && s.developer.get(),
            move || {
                toggle(
                    "开发者模式",
                    || true,
                    move || {
                        s.developer.set(false);
                        s.prefs.update(|p| p.developer_mode = false);
                        if s.busy
                            .get_untracked()
                            .is_some_and(|v| v.0 == Page::Developer)
                        {
                            s.stop();
                        }
                        s.tools.deactivate_dev_mode();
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
            s.tools.activate_dev_mode();
            s.prefs.update(|p| p.developer_mode = true);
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
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .mt(px(4.))
                .child(line(
                    format!("版本 {}", crate::identity::DISPLAY_VERSION),
                    13.,
                    t.muted,
                ))
                .when(
                    crate::identity::is_prerelease_version(crate::identity::DISPLAY_VERSION),
                    |v| {
                        v.child(
                            view()
                                .rounded(px(4.))
                                .bg(t.hover_bg())
                                .px(px(6.))
                                .py(px(1.))
                                .child(line("测试版", 11., t.muted)),
                        )
                    },
                ),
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
                                    format!("版本 {}", crate::identity::DISPLAY_VERSION),
                                    12.,
                                    t.muted,
                                ))
                                .when(
                                    crate::identity::is_prerelease_version(
                                        crate::identity::DISPLAY_VERSION,
                                    ),
                                    |v| {
                                        v.child(
                                            view()
                                                .rounded(px(4.))
                                                .bg(t.hover_bg())
                                                .px(px(6.))
                                                .py(px(1.))
                                                .child(line("测试版", 11., t.muted)),
                                        )
                                    },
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
    settings_url: Option<&'static str>,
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
    let last_key = stored(None::<(u32, String, String, bool)>);
    effect(move || {
        let focused = focus.get();
        let recheck = s.recheck.get();
        let (name, models) = input.get();
        let refresh_models = detail.get();
        let key = (recheck, name.clone(), models.clone(), refresh_models);
        let key_changed = last_key.with(|prev| {
            let changed = prev.as_ref() != Some(&key);
            *prev = Some(key);
            changed
        });
        if !focused && !key_changed {
            return;
        }
        s.checking.set(true);
        s.spawn_app(async move {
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
pub(crate) fn needs_macos_input_monitoring(p: &application::Preferences) -> bool {
    let is_caps = crate::shortcuts::is_capslock_shortcut;
    p.shortcuts.0.iter().any(|b| is_caps(&b.key))
        || p.profiles
            .iter()
            .any(|pr| pr.enabled && is_caps(&pr.shortcut_key))
        || p.assistant_keys.iter().any(|k| is_caps(k))
        || is_caps(&p.caption_key)
}

fn checks(s: Studio) -> Vec<Check> {
    let _ = s.downloads.extra_installed.get();
    let (model, device, extra_asr_state, orb_trigger) = s.prefs.with(|p| {
        let extra = p
            .selection
            .extra_local_asr
            .get(&Recognition::Dictation)
            .map(String::as_str)
            .filter(|id| !id.trim().is_empty())
            .map(|id| {
                if let Some(pack) = crate::packs::find_installed_extra_pack(id)
                    && pack.kind() == crate::packs::ExtraPackKind::Asr
                {
                    (
                        pack.display_name(),
                        true,
                        pack.mode(p) != crate::application::LocalModelMode::Off,
                    )
                } else {
                    (id.to_owned(), false, false)
                }
            });
        (
            p.speech_model(Recognition::Dictation),
            p.mic.clone(),
            extra,
            p.orb.enabled || p.mouse_gesture.active(),
        )
    });
    let models = s.available();
    let route = s.prefs.with(|p| p.online_asr(Recognition::Dictation));
    let ready = match route {
        Ok(Some(_)) => true,
        Ok(None) => match &extra_asr_state {
            Some((_, installed, enabled)) => *installed && *enabled,
            None => models.has(model),
        },
        Err(_) => false,
    };
    let mic = s
        .mic_status
        .get()
        .unwrap_or_else(|| Err("正在检查环境…".into()));
    let key = shortcuts::key_label(s);
    let mic_perm = crate::onboarding::microphone_permission_status();
    let mic_restricted = mic_perm == crate::onboarding::MicPermission::Restricted;
    let mic_denied = mic_perm == crate::onboarding::MicPermission::Denied;
    let mic_not_determined = mic_perm == crate::onboarding::MicPermission::NotDetermined;
    let mic_ok = mic.is_ok() && !mic_denied && !mic_restricted;
    let mic_url = if (!mic_ok || mic_not_determined) && !mic_restricted {
        Some(if cfg!(windows) {
            "ms-settings:privacy-microphone"
        } else {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        })
    } else {
        None
    };
    #[allow(unused_mut)]
    let mut items = vec![
        Check {
            title: "麦克风",
            ok: mic_ok && !mic_not_determined,
            detail: if mic_restricted {
                "麦克风被这台电脑的管理策略禁用".into()
            } else if mic_denied {
                "系统麦克风权限未开启，请在系统隐私设置中允许桌面应用访问麦克风。".into()
            } else if mic_not_determined {
                "尚未授予系统麦克风权限，首次开始听写时将弹出授权提示，或可前往系统设置开启。".into()
            } else {
                match mic {
                    Ok(()) => {
                        if device.is_empty() {
                            "系统默认".into()
                        } else {
                            device
                        }
                    }
                    Err(e) => e,
                }
            },
            settings_url: mic_url,
        },
        Check {
            title: "语音识别",
            ok: ready,
            detail: if let Ok(Some(m)) = route {
                if crate::engine::cloud::is_apple_speech_id(&m.id) {
                    format!("{} · 本机", m.label)
                } else {
                    format!("{} · 云端", m.label)
                }
            } else if let Err(e) = route {
                e.into()
            } else if let Some((name, installed, enabled)) = extra_asr_state {
                format!(
                    "{name} · {}",
                    if installed && enabled {
                        "模型文件已就绪"
                    } else if installed {
                        "已停用，请在本地模型中启用"
                    } else {
                        "请在本地模型中检查模型目录"
                    }
                )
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
            settings_url: None,
        },
        Check {
            title: "快捷键",
            ok: orb_trigger || shortcuts::primary(s).is_some(),
            detail: format!("全局听写 · {key}"),
            settings_url: None,
        },
        Check {
            title: "偏好设置",
            ok: s.preview || s.can_save.get(),
            detail: if s.preview || s.can_save.get() {
                if crate::identity::IS_BETA {
                    "使用测试版独立数据目录"
                } else {
                    "正常读取并自动保存"
                }
            } else {
                "偏好读取失败，已暂停自动保存"
            }
            .into(),
            settings_url: None,
        },
    ];
    #[cfg(target_os = "macos")]
    {
        let ax_ok = crate::onboarding::mac_perm::accessibility_granted();
        let screen_ok = crate::onboarding::mac_perm::screen_recording_granted();
        let im_ok = crate::onboarding::mac_perm::input_monitoring_granted();
        let needs_im = s.prefs.with(needs_macos_input_monitoring);
        let gesture_active = s.prefs.with(|p| p.mouse_gesture.active());
        let gesture_err = s.gesture_error.get().map(|(_, err)| err);
        let gesture_needs_im = gesture_active && !im_ok && (!ax_ok || gesture_err.is_some());
        let translocated = crate::macos_native::running_from_translocated_or_volume();
        items.push(Check {
            title: "辅助功能权限",
            ok: ax_ok,
            detail: if ax_ok {
                "已授权，可正常响应全局快捷键与自动上屏文字。".into()
            } else if translocated {
                "当前从安装包或临时目录运行，请先将「说吧!」拖入「应用程序」文件夹后打开再授权".into()
            } else {
                "用于全局快捷键与自动上屏文字；如未生效请前往系统设置授权。".into()
            },
            settings_url: (!ax_ok).then_some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            ),
        });
        items.push(Check {
            title: "屏幕录制权限",
            ok: screen_ok,
            detail: if screen_ok {
                "已授权，可使用看屏识词与智能助手看屏截图。".into()
            } else {
                "未授权，将无法使用看屏识词与智能助手看屏截图。".into()
            },
            settings_url: (!screen_ok).then_some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            ),
        });
        if im_ok || needs_im || gesture_needs_im {
            items.push(Check {
                title: "输入监控权限",
                ok: im_ok,
                detail: if im_ok {
                    "已授权，可正常监听 Caps Lock 等系统按键。".into()
                } else if needs_im {
                    "已绑定 Caps Lock，需要授权输入监控权限才能生效。".into()
                } else if let Some(err) = gesture_err {
                    format!("鼠标手势暂不可用：{err}")
                } else {
                    "已启用鼠标手势，授权辅助功能或输入监控任一项即可生效。".into()
                },
                settings_url: (!im_ok).then_some(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
                ),
            });
        }
    }
    items
}
fn summary(list: &[Check]) -> String {
    let pending = list.iter().filter(|v| !v.ok).count();
    if pending == 0 {
        "所有关键能力均可用".into()
    } else {
        format!("{pending} 项需要处理")
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingAction {
    Environment,
    Models {
        tab: usize,
        custom_provider: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingSummary {
    pub message: String,
    pub action: PendingAction,
}

fn non_blocking_pending_message(title: &str) -> &'static str {
    match title {
        "麦克风" => match crate::onboarding::microphone_permission_status() {
            crate::onboarding::MicPermission::NotDetermined => "尚未授予系统麦克风权限",
            crate::onboarding::MicPermission::Restricted => "麦克风被系统策略禁用",
            crate::onboarding::MicPermission::Denied => "系统麦克风权限未开启",
            crate::onboarding::MicPermission::Allowed => "未检测到可用麦克风",
        },
        "语音识别" => "语音识别模型未就绪",
        "快捷键" => "尚未设置全局听写快捷键",
        "屏幕录制权限" => "看屏功能需要屏幕录制权限",
        "输入监控权限" => "鼠标手势需要输入监控权限",
        _ => "1 项需要处理",
    }
}

pub(crate) fn pending_summary(s: Studio) -> Option<PendingSummary> {
    let _ = (s.foreground.get(), lifecycle(), s.recheck.get());
    if s.preview || s.mic_status.get().is_none() || !s.can_save.get() {
        return None;
    }
    let needs_im = cfg!(target_os = "macos") && s.prefs.with(needs_macos_input_monitoring);
    let needs_screen = cfg!(target_os = "macos")
        && s.prefs.with(|p| p.context_enabled() || p.active_ask_vision_authorized());
    let mac_mic_denied =
        cfg!(target_os = "macos") && crate::onboarding::microphone_permission_denied();
    let list = checks(s);
    let pending: Vec<&Check> = list
        .iter()
        .filter(|item| {
            if item.ok || item.title == "偏好设置" {
                return false;
            }
            if cfg!(target_os = "macos") {
                match item.title {
                    "辅助功能权限" => return false,
                    "麦克风" if mac_mic_denied => return false,
                    "输入监控权限" if needs_im => return false,
                    "屏幕录制权限" if !needs_screen => return false,
                    _ => {}
                }
            }
            true
        })
        .collect();
    if pending.is_empty() {
        return None;
    }
    if pending.len() == 1 && pending[0].title == "语音识别" {
        let installed = s.installed.get();
        let action = s
            .prefs
            .with(|p| crate::panels::asr_usage_issue(p, installed, Recognition::Dictation))
            .and_then(|issue| issue.action)
            .map_or(PendingAction::Environment, |(_, tab, custom_provider)| {
                PendingAction::Models {
                    tab,
                    custom_provider,
                }
            });
        return Some(PendingSummary {
            message: non_blocking_pending_message("语音识别").to_owned(),
            action,
        });
    }
    let count = pending.len();
    let message = if count == 1 {
        non_blocking_pending_message(pending[0].title).to_owned()
    } else {
        format!("{count} 项需要处理")
    };
    Some(PendingSummary {
        message,
        action: PendingAction::Environment,
    })
}

pub fn environment(s: Studio) -> View {
    let t = theme();
    let perm_tick = signal(0u64);
    #[cfg(target_os = "macos")]
    {
        let alive = stored(true);
        cleanup(move || {
            alive.replace(false);
        });
        if !s.preview {
            spawn(async move {
                loop {
                    timer(std::time::Duration::from_millis(1200)).await;
                    if !alive.get() || s.exiting.get() {
                        break;
                    }
                    if let Some(cur) = perm_tick.try_get() {
                        let _ = perm_tick.try_set(cur.wrapping_add(1));
                    } else {
                        break;
                    }
                }
            });
        }
    }
    let current = computed(move || {
        let _ = perm_tick.get();
        checks(s)
    });
    let checking = move || s.checking.get();
    #[cfg(target_os = "macos")]
    let resetting = signal(false);
    #[cfg(target_os = "macos")]
    let reset_note = signal(Option::<(bool, String)>::None);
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
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .when(cfg!(target_os = "macos"), |v| {
                            #[cfg(target_os = "macos")]
                            {
                                v.child(dynamic(move || {
                                    let _ = perm_tick.get();
                                    let needs_im = s.prefs.with(needs_macos_input_monitoring);
                                    let gesture_im_err = s.prefs.with(|p| p.mouse_gesture.active())
                                        && s.gesture_error.with(Option::is_some);
                                    let any_missing = !crate::onboarding::mac_perm::accessibility_granted()
                                        || !crate::onboarding::mac_perm::screen_recording_granted()
                                        || ((needs_im || gesture_im_err)
                                            && !crate::onboarding::mac_perm::input_monitoring_granted())
                                        || crate::onboarding::microphone_permission_denied();
                                    if !any_missing {
                                        return view().into_element();
                                    }
                                    let busy = resetting.get();
                                    secondary(if busy { "重置中…" } else { "重置失效权限" }, move || {
                                        if resetting.get_untracked() {
                                            return;
                                        }
                                        resetting.set(true);
                                        reset_note.set(None);
                                        s.spawn_app(async move {
                                            let res = nsh_core::element::blocking(
                                                crate::macos_native::reset_all_stale_tcc_permissions,
                                            )
                                            .await
                                            .map_err(|e| format!("重置权限失败：{e}"))
                                            .and_then(|r| r);
                                            let _ = resetting.try_set(false);
                                            match res {
                                                Ok(reset_list) => {
                                                    crate::onboarding::mac_perm::mark_all_stale_resets_done();
                                                    let msg = if reset_list.is_empty() {
                                                        "未检测到需要重置的失效权限记录，请点击下方「打开系统设置」授权。".to_owned()
                                                    } else {
                                                        "已重置失效的旧签名权限记录，请点击下方对应项的「打开系统设置」重新允许。".to_owned()
                                                    };
                                                    let _ = reset_note.try_set(Some((false, msg)));
                                                    if let Some(n) = perm_tick.try_get() {
                                                        let _ = perm_tick.try_set(n.wrapping_add(1));
                                                    }
                                                    if let Some(n) = s.recheck.try_get() {
                                                        let _ = s.recheck.try_set(n.wrapping_add(1));
                                                    }
                                                }
                                                Err(err) => {
                                                    let _ = reset_note.try_set(Some((true, err)));
                                                }
                                            }
                                        });
                                    })
                                    .disabled(move || resetting.get())
                                    .tooltip(tip("仅清理当前未生效的旧签名系统权限记录，不会影响已正常生效的权限。"))
                                    .into_element()
                                }))
                            }
                            #[cfg(not(target_os = "macos"))]
                            {
                                v
                            }
                        })
                        .child(
                            secondary("重新检查", move || {
                                s.recheck.update(|v| *v += 1);
                            })
                            .disabled(checking),
                        ),
                ),
        )
        .when(cfg!(target_os = "macos"), |v| {
            #[cfg(target_os = "macos")]
            {
                v.child(dynamic(move || match reset_note.get() {
                    Some((is_err, msg)) => line(msg, 12., if is_err { t.err } else { t.subtle })
                        .pb(px(10.))
                        .into_element(),
                    None => view().into_element(),
                }))
            }
            #[cfg(not(target_os = "macos"))]
            {
                v
            }
        })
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
                        t.warn,
                        "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M12 7v6m0 3v1",
                        "待处理",
                    )
                };
                view()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .py(px(12.))
                    .flex_row()
                    .items_center()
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
                    .when_some(item.settings_url, |v, url| {
                        v.child(secondary("打开系统设置", move || {
                            use crate::onboarding::mac_perm::{MacPermKind, spawn_grant_permission};
                            if url.ends_with("Privacy_Accessibility") {
                                spawn_grant_permission(s, MacPermKind::Accessibility);
                            } else if url.ends_with("Privacy_ScreenCapture") {
                                spawn_grant_permission(s, MacPermKind::ScreenRecording);
                            } else if url.ends_with("Privacy_ListenEvent") {
                                spawn_grant_permission(s, MacPermKind::InputMonitoring);
                            } else if url.ends_with("Privacy_Microphone") {
                                spawn_grant_permission(s, MacPermKind::Microphone);
                            } else {
                                s.spawn_app(async move {
                                    let _ = nsh_core::element::open_url(url).await;
                                });
                            }
                        }))
                    })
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
            let list = checks(s);
            let ready = list.iter().all(|item| item.ok);
            let color = if ready { t.success } else { t.warn };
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

#[cfg(test)]
mod tests {
    use super::needs_macos_input_monitoring;
    use crate::application::{Binding, Preferences, Shortcuts};

    #[test]
    fn input_monitoring_detection_only_requires_capslock_bindings() {
        let mut p = Preferences::default();
        p.shortcuts = Shortcuts(vec![Binding {
            key: "alt+space".into(),
            hold: false,
        }]);
        p.assistant_keys = ["alt+t".into(), "alt+e".into(), "alt+q".into()];
        p.caption_key.clear();
        p.mouse_gesture.shake = false;
        p.mouse_gesture.rapid = false;
        assert!(!needs_macos_input_monitoring(&p));

        p.mouse_gesture.shake = true;
        p.mouse_gesture.rapid = true;
        assert!(!needs_macos_input_monitoring(&p));
        p.mouse_gesture.shake = false;
        p.mouse_gesture.rapid = false;

        p.shortcuts.0[0].key = "fn".into();
        assert!(!needs_macos_input_monitoring(&p));

        p.shortcuts.0[0].key = "mousex1".into();
        assert!(!needs_macos_input_monitoring(&p));

        p.shortcuts.0[0].key = "mediaplaypause".into();
        assert!(!needs_macos_input_monitoring(&p));

        p.shortcuts.0[0].key = "cmd+capslock".into();
        assert!(needs_macos_input_monitoring(&p));

        p.shortcuts.0[0].key = "alt+space".into();
        p.caption_key = "capslock".into();
        assert!(needs_macos_input_monitoring(&p));

        p.caption_key.clear();
        p.assistant_keys[0] = "caps_lock".into();
        assert!(needs_macos_input_monitoring(&p));
    }
}
