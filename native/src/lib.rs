use nsh_core::prelude::*;

pub const ID: &str = "com.henjicc.sayit.nshbeta";
pub mod application;
#[cfg(any(windows, target_os = "macos"))]
mod comparison;
#[cfg(any(windows, target_os = "macos"))]
mod cues;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use std::eprintln as dlog;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/cancellation.rs"]
pub mod cancellation;
#[cfg(any(windows, target_os = "macos"))]
pub mod engine;
#[cfg(windows)]
#[path = "../../src-tauri/src/desktop/system_mute.rs"]
mod system_mute;
#[cfg(windows)]
#[path = "../../src-tauri/src/windows_native.rs"]
mod windows_native;

#[cfg(any(windows, target_os = "macos"))]
mod about;
#[cfg(windows)]
mod answer;
#[cfg(windows)]
mod indicator;
#[cfg(windows)]
mod orb;
#[cfg(windows)]
mod recorder_overlay;
#[cfg(windows)]
mod subtitle_overlay;
#[cfg(any(windows, target_os = "macos"))]
mod audio_dsp;
#[cfg(any(windows, target_os = "macos"))]
mod benchmark;
#[cfg(any(windows, target_os = "macos"))]
mod broadcast;
#[cfg(windows)]
mod win_hotkey;
#[cfg(any(windows, target_os = "macos"))]
mod context;
#[cfg(any(windows, target_os = "macos"))]
mod context_panel;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/learning/correction.rs"]
mod correction;
#[cfg(any(windows, target_os = "macos"))]
mod demo;
#[cfg(any(windows, target_os = "macos"))]
mod developer;
#[cfg(any(windows, target_os = "macos"))]
mod formal_migration;
#[cfg(any(windows, target_os = "macos"))]
mod history;
#[cfg(any(windows, target_os = "macos"))]
mod history_db;
pub mod i18n;
#[cfg(windows)]
mod ime_panel;
#[cfg(any(windows, target_os = "macos"))]
mod intent_panel;
#[cfg(any(windows, target_os = "macos"))]
mod interpret;
#[cfg(any(windows, target_os = "macos"))]
mod lab;
#[cfg(any(windows, target_os = "macos"))]
mod lexicon_panel;
#[cfg(any(windows, target_os = "macos"))]
mod mcp;
#[cfg(any(windows, target_os = "ios", target_os = "android"))]
mod mobile;
#[cfg(any(windows, target_os = "macos"))]
mod model_list;
#[cfg(any(windows, target_os = "macos"))]
mod model_sources;
#[cfg(windows)]
#[path = "../../src-tauri/src/desktop/native_win/platform.rs"]
mod native_win;
#[cfg(any(windows, target_os = "macos"))]
mod onboarding;
#[cfg(any(windows, target_os = "macos"))]
mod packs;
#[cfg(any(windows, target_os = "macos"))]
mod panels;
#[cfg(any(windows, target_os = "macos"))]
mod picker;
#[cfg(any(windows, target_os = "macos"))]
mod plugins;
#[cfg(any(windows, target_os = "macos"))]
mod polish;
#[cfg(any(windows, target_os = "macos"))]
mod polish_panel;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/process_name.rs"]
mod process;
#[cfg(any(windows, target_os = "macos"))]
mod profile_panel;
#[cfg(any(windows, target_os = "macos"))]
mod provider;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/scene_apps.rs"]
mod scene_apps;
#[cfg(any(windows, target_os = "macos"))]
mod scene_settings;
#[cfg(any(windows, target_os = "macos"))]
mod scenes;
#[cfg(any(windows, target_os = "macos"))]
mod search;
#[cfg(any(windows, target_os = "macos"))]
mod services;
mod settings;
#[cfg(any(windows, target_os = "macos"))]
mod settings_ext;
#[cfg(any(windows, target_os = "macos"))]
mod shortcuts;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/smart_prompt.rs"]
mod smart_prompt;
#[cfg(any(windows, target_os = "macos"))]
mod snippet_panel;
pub mod snippets;
#[cfg(any(windows, target_os = "macos"))]
mod startup;
#[cfg(any(windows, target_os = "macos"))]
mod state;
#[cfg(windows)]
mod texture;
mod widgets;

#[cfg(any(windows, target_os = "macos"))]
mod rule_panel;
mod rules;
#[cfg(any(windows, target_os = "macos"))]
mod script;
#[cfg(any(windows, target_os = "macos"))]
mod template_panel;
#[cfg(any(windows, target_os = "macos"))]
mod templates;
#[cfg(any(windows, target_os = "macos"))]
mod timeline;
#[cfg(any(windows, target_os = "macos"))]
mod transcript;
#[cfg(any(windows, target_os = "macos"))]
mod workspace;
#[cfg(any(windows, target_os = "macos"))]
use application::Layout;
use application::Page;
#[cfg(any(windows, target_os = "macos"))]
use nsh_core::{
    desktop::{QuitMode, WindowAttributes},
    element::desktop as desk,
};
#[cfg(target_os = "macos")]
use nsh_core::desktop::{WindowKind, WindowLevel};
#[cfg(any(windows, target_os = "macos"))]
use state::{Activity, Studio};
use widgets::*;

#[cfg(any(windows, target_os = "macos"))]
fn studio_attributes() -> WindowAttributes {
    let mut attrs = WindowAttributes::default();
    let mut title = nsh_core::desktop::TitleBarOptions::default();
    title.style = nsh_core::desktop::TitleBarStyle::Hidden;
    title.height = Some(px(42.));
    attrs.title_bar = Some(title);
    attrs.transparent = Some(true);
    attrs.min_size = Some(Some(size(px(360.), px(360.))));
    attrs
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_window(s: Studio) {
    if s.preview {
        return;
    }
    let attrs = studio_attributes();
    let window = desk::window()
        .id("studio")
        .title(i18n::t("说吧！测试版").into_owned())
        .default_size(size(px(1060.), px(720.)))
        .restore_bounds(true)
        .attributes(attrs)
        .on_close_press(move |_| {
            // 关闭主窗口仅收起到托盘，绝不中断正在进行的实时字幕、会议录音或语音听写，
            // 同时复位快捷键录制态避免钩子继续吞键。
            #[cfg(windows)]
            crate::win_hotkey::set_capturing(false);
        })
        .content(move || {
            engine::residency::studio_opened();
            effect(move || {
                s.foreground
                    .set(desk::window_state().is_some_and(|w| w.visible && w.focused))
            });
            cleanup(move || {
                s.foreground.try_set(false);
            });
            workspace::workspace(s)
        });
    if desk::open_window(window).is_none() {
        s.message.set("无法打开测试版主窗口".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn toggle_dictation(s: Studio) {
    match s.busy.get_untracked() {
        Some((Page::Dictation, Activity::Mic)) => s.stop(),
        Some(_) => studio_window(s),
        None => {
            if !s.try_go(Page::Dictation) {
                return;
            }
            studio_window(s);
            s.start(Page::Dictation, engine::Source::Live)
        }
    }
}

#[cfg(windows)]
mod delivery;
#[cfg(windows)]
mod gestures;
#[cfg(windows)]
mod ocr;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod screenshot;
#[cfg(windows)]
pub use screenshot::render_snapshot;

#[component]
pub fn SayIt() -> impl IntoElement {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        mobile::home(true, false)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        desktop_app()
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn desktop_app() -> AnyElement {
    let s = Studio::new(true);
    i18n::set_active(i18n::resolve(
        &s.prefs.with_untracked(|p| p.ui_locale.clone()),
    ));
    #[cfg(windows)]
    answer::attach(s);
    #[cfg(windows)]
    cleanup(system_mute::restore_system_mute_if_active);
    engine::residency::watch(s);
    cues::configure(s);
    settings_ext::watch_updates(s);
    #[cfg(windows)]
    ime_panel::watch(s);
    let microphone = computed(move || s.microphone());
    effect(move || {
        let (name, hold) = microphone.get();
        if let Err(e) = s.input.get().configure(name, hold) {
            s.message.set(e)
        }
    });
    shortcuts::bind(s, true);
    desk::set_quit_mode(QuitMode::Explicit);
    let tray_mics = signal(Vec::<String>::new());
    let last_mic_scan = stored(None::<std::time::Instant>);
    let refresh_tray_mics = move || {
        if last_mic_scan
            .get()
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(1500))
        {
            return;
        }
        last_mic_scan.replace(Some(std::time::Instant::now()));
        spawn(async move {
            if let Ok(Ok(list)) = nsh_core::element::blocking(|| engine::devices(false)).await {
                let names: Vec<String> = list
                    .into_iter()
                    .filter_map(|d| match d {
                        engine::Device::Input(name) if !name.is_empty() => Some(name),
                        _ => None,
                    })
                    .collect();
                if tray_mics.try_get().as_ref() != Some(&names) {
                    let _ = tray_mics.try_set(names);
                }
            }
        });
    };
    refresh_tray_mics();
    let tray_state = computed(move || {
        let loc = i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
        let captions_running = s.busy.get() == Some((Page::Captions, Activity::Mic));
        let mode_locked = s.mode_locked();
        let (orb_enabled, polish, execution, mic) = s.prefs.with(|p| {
            (p.orb.enabled, p.polish, p.execution, p.mic.clone())
        });
        let mics = tray_mics.get();
        let installed = s.installed.get();
        let model_updates = s
            .prefs
            .with(|p| s.downloads.visible_update_count(p, installed));
        let plugin_updates = s.plugins.update_count();
        let app_update = s.update_check.with(|u| u.available.is_some());
        let has_updates = app_update || model_updates > 0 || plugin_updates > 0;
        (loc, captions_running, mode_locked, orb_enabled, polish, execution, mic, mics, has_updates)
    });
    effect(move || {
        use application::ExecutionMode;
        let (loc, captions_running, mode_locked, orb_enabled, polish, execution, mic, mics, has_updates) =
            tray_state.get();
        i18n::set_active(loc);
        let tr = |zh: &str, hant: &str, en: &str| match loc {
            i18n::Locale::ZhHans => zh.to_owned(),
            i18n::Locale::ZhHant => hant.to_owned(),
            i18n::Locale::En => en.to_owned(),
        };
        let mode_menu = desk::MenuItem::submenu(
            tr("运行模式", "執行模式", "Run Mode"),
            [
                desk::MenuItem::new(tr("自定义", "自訂", "Custom"))
                    .checked(execution == ExecutionMode::Custom)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_locked() {
                            s.switch_execution(ExecutionMode::Custom);
                        }
                    }),
                desk::MenuItem::new(tr("纯本地", "純本機", "Local Only"))
                    .checked(execution == ExecutionMode::Local)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_locked() {
                            s.switch_execution(ExecutionMode::Local);
                        }
                    }),
                desk::MenuItem::new(tr("纯云端", "純雲端", "Cloud Only"))
                    .checked(execution == ExecutionMode::Cloud)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_locked() {
                            s.switch_execution(ExecutionMode::Cloud);
                        }
                    }),
            ],
        );
        let mut mic_items = vec![
            desk::MenuItem::new(tr("系统默认", "系統預設", "System Default"))
                .checked(mic.is_empty())
                .on_select(move || s.prefs.update(|p| p.mic.clear())),
        ];
        if !mics.is_empty() {
            mic_items.push(desk::MenuItem::separator());
            for name in mics {
                let checked = name == mic;
                let selected = name.clone();
                mic_items.push(
                    desk::MenuItem::new(name)
                        .checked(checked)
                        .on_select(move || {
                            let target = selected.clone();
                            s.prefs.update(|p| p.mic = target);
                        }),
                );
            }
        }
        let mic_menu = desk::MenuItem::submenu(tr("麦克风", "麥克風", "Microphone"), mic_items);
        let open_page = move |page: Page| {
            studio_window(s);
            let _ = s.try_go(page);
        };
        desk::set_tray(
            desk::tray()
                .tooltip(i18n::t_for(loc, "说吧！测试版").into_owned())
                .on_click(move |_| {
                    refresh_tray_mics();
                    studio_window(s);
                })
                .menu([
                    desk::MenuItem::new(tr("打开说吧!", "開啟說吧!", "Open SayIt"))
                        .on_select(move || {
                            refresh_tray_mics();
                            studio_window(s);
                        }),
                    desk::MenuItem::separator(),
                    desk::MenuItem::new(if captions_running {
                        tr("停止实时字幕", "停止即時字幕", "Stop Live Subtitles")
                    } else {
                        tr("开始实时字幕", "開始即時字幕", "Start Live Subtitles")
                    })
                    .on_select(move || {
                        if s.busy.get_untracked() == Some((Page::Captions, Activity::Mic)) {
                            s.stop();
                        } else if s.busy.get_untracked().is_none()
                            && !s.prefs.with_untracked(|p| p.needs_setup)
                            && s.modal.get_untracked() != Some(crate::onboarding::DIALOG)
                        {
                            s.start(Page::Captions, engine::Source::Live);
                        }
                    }),
                    desk::MenuItem::new(tr("悬浮球", "懸浮球", "Floating Orb"))
                        .checked(orb_enabled)
                        .on_select(move || s.prefs.update(|p| p.orb.enabled = !p.orb.enabled)),
                    desk::MenuItem::new(tr("智能处理", "智慧處理", "Smart Polish"))
                        .checked(polish)
                        .on_select(move || s.prefs.update(|p| p.polish = !p.polish)),
                    mode_menu,
                    mic_menu,
                    desk::MenuItem::separator(),
                    desk::MenuItem::new(tr("转写录音…", "轉錄錄音…", "Transcribe Audio…"))
                        .on_select(move || open_page(Page::Transcript)),
                    desk::MenuItem::new(tr("历史记录", "歷史紀錄", "History"))
                        .on_select(move || open_page(Page::History)),
                    desk::MenuItem::new(tr("设置…", "設定…", "Settings…"))
                        .on_select(move || open_page(Page::Settings)),
                    desk::MenuItem::new(if has_updates {
                        tr("检查更新（有可用更新）", "檢查更新（有可用更新）", "Updates Available")
                    } else {
                        tr("检查更新", "檢查更新", "Check for Updates")
                    })
                    .on_select(move || {
                        studio_window(s);
                        let installed = s.installed.get_untracked();
                        let model_n = s
                            .prefs
                            .with_untracked(|p| s.downloads.visible_update_count_untracked(p, installed));
                        if s.plugins.update_count() > 0 || model_n > 0 {
                            let _ = s.try_go(Page::Models);
                        } else {
                            let _ = s.try_go(Page::Settings);
                            crate::settings_ext::check_updates_now(s, true);
                        }
                    }),
                    desk::MenuItem::separator(),
                    desk::MenuItem::new(tr("退出说吧!", "結束說吧!", "Quit SayIt"))
                        .on_select(move || s.quit()),
                ]),
        );
    });
    desk::on_reopen(move || studio_window(s));
    spawn(async move {
        loop {
            next_second_instance().await;
            studio_window(s);
        }
    });
    if !startup::tray_only(s) {
        studio_window(s);
    }
    // 支持双击或命令行传入 .sayit 插件/模型包自动打开安装预览（对齐主分支）。
    if let Some(sayit_path) = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("sayit"))
                && p.is_file()
        })
    {
        studio_window(s);
        s.plugins.enqueue_inspect(s, vec![sayit_path]);
    }
    let desktop_caption = broadcast::route(s);
    #[cfg(windows)]
    {
        orb::attach(s);
        orb_menu::attach(s);
        subtitle_overlay::attach(s, desktop_caption);
        recorder_overlay::attach(s);
        gestures::bind(s);
        cleanup(|| {
            indicator::finish(None);
            orb::shutdown();
            subtitle_overlay::hide();
            recorder_overlay::hide();
        });
        return view().into_element();
    }
    #[cfg(not(windows))]
    {
    let mut panel = WindowAttributes::default();
    panel.level = Some(WindowLevel::Floating);
    let mut bar = nsh_core::desktop::TitleBarOptions::default();
    bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
    panel.title_bar = Some(bar);
    panel.transparent = Some(true);
    panel.activate = Some(false);
    panel.resizable = Some(false);
    let caption = desk::window()
        .id("captions")
        .title(i18n::t("实时字幕 · 测试版").into_owned())
        .kind(WindowKind::Panel)
        .attributes(panel.clone())
        .default_size(size(px(720.), px(118.)))
        .open(desktop_caption)
        .on_open_change(move |e| {
            if !e.open && desktop_caption.get_untracked() {
                s.floating.set(false)
            }
        })
        .content(move || workspace::caption(s));
    let position = desk::displays()
        .into_iter()
        .find(|d| d.primary)
        .map(|d| {
            let b = d.visible_bounds;
            nsh_core::desktop::WindowPosition::At(point(
                b.origin.x + px((b.size.width.0 - 208.) / 2.),
                b.origin.y + px(24.),
            ))
        })
        .unwrap_or(nsh_core::desktop::WindowPosition::Center);
    let mut recorder_panel = panel.clone();
    recorder_panel.min_size = Some(Some(size(px(208.), px(36.))));
    recorder_panel.max_size = recorder_panel.min_size;
    let recorder = desk::window()
        .id("meeting-recorder")
        .title(i18n::t("会议录制 · 测试版").into_owned())
        .kind(WindowKind::Panel)
        .attributes(recorder_panel)
        .default_size(size(px(208.), px(36.)))
        .default_position(position)
        .restore_bounds(true)
        .open(move || s.busy.get() == Some((Page::Transcript, Activity::Mic)))
        .on_open_change(move |e| {
            if !e.open && s.busy.get_untracked() == Some((Page::Transcript, Activity::Mic)) {
                s.stop()
            }
        })
        .content(move || workspace::recorder(s));
    let orb_open = computed(move || {
        s.prefs.with(|p| p.orb.enabled && !p.needs_setup)
            && s.modal.get() != Some(crate::onboarding::DIALOG)
    });
    let orb = desk::window()
        .id("orb")
        .title(i18n::t("说吧！悬浮球 · 测试版").into_owned())
        .kind(WindowKind::Panel)
        .attributes(panel)
        .default_size(size(px(56.), px(56.)))
        .open(orb_open)
        .restore_bounds(true)
        .on_open_change(move |e| {
            if !s.exiting.get()
                && (e.open
                    || (!s.prefs.with_untracked(|p| p.needs_setup)
                        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG)))
            {
                s.prefs.update(|p| p.orb.enabled = e.open);
            }
        })
        .content(move || {
            let display = computed(move || desk::window_state().and_then(|w| w.display));
            let extent = computed(move || {
                let short = display
                    .get()
                    .and_then(desk::display)
                    .map(|d| d.bounds.size.width.0.min(d.bounds.size.height.0))
                    .unwrap_or(1080.);
                application::orb_extent_dip(s.prefs.with(|p| p.orb.size), short)
            });
            effect(move || {
                let side = extent.get();
                desk::current_window().set_bounds(nsh_core::desktop::WindowFrame {
                    x: None,
                    y: None,
                    width: Some(px(side)),
                    height: Some(px(side)),
                    animated: Some(false),
                });
            });
            dynamic(move || {
                let side = extent.get();
                let active = matches!(s.busy.get(), Some((Page::Dictation, Activity::Mic)));
                orb_button(s, side, active, move || {
                    toggle_dictation(s)
                })
            })
        });
    view()
        .child(caption)
        .child(recorder)
        .child(orb)
        .into_element()
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod orb_menu;

#[cfg(any(windows, target_os = "macos"))]
fn orb_button(s: Studio, side: f32, active: bool, start: impl Fn() + 'static) -> View {
    let (accent_color, orb) = s.prefs.with(|p| (p.colors.accent, p.orb.clone()));
    let control = Control::new(accent_color);
    let face = if active { RED } else { control.bg };
    let border_alpha = if orb.glass_enabled && orb.glass_border > 0 {
        ((orb.glass_border as f32 / 30.0) * 180.0).round() as u32
    } else {
        0
    };
    let glass_alpha = if orb.glass_enabled && !active {
        let base_a = (orb.opacity as f32 / 100.0).clamp(0.4, 1.0);
        let tint_factor = 0.55 + (orb.glass_tint as f32 / 40.0) * 0.45;
        (base_a * tint_factor).clamp(0.35, 1.0)
    } else {
        orb.opacity as f32 / 100.
    };
    action("开始或结束听写", start)
        .window_drag(true)
        .focusable(false)
        .px(px(0.))
        .w(px(side))
        .h(px(side))
        .rounded_full()
        .bg(rgb(face))
        .when(border_alpha > 0, |v| {
            v.border_1()
                .border_color(rgba((0xffffff << 8) | border_alpha))
        })
        .hover(move |v| v.bg(rgb(face)))
        .opacity(glass_alpha)
        .on_context_menu(move |_: &ContextMenuEvent| {
            if active {
                if s.busy.get_untracked() == Some((Page::Dictation, Activity::Mic)) {
                    s.cancel_active();
                }
            } else {
                orb_menu::open(s);
            }
        })
        .child(icon(
            Page::Dictation,
            if active { 0xffffff } else { control.fg },
            side * 0.48,
        ))
}
