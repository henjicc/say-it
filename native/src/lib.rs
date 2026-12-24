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
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/desktop/system_mute.rs"]
mod system_mute;
#[cfg(windows)]
#[path = "../../src-tauri/src/windows_native.rs"]
mod windows_native;
#[cfg(target_os = "macos")]
#[path = "../../src-tauri/src/macos_native.rs"]
mod macos_native;
#[cfg(any(windows, target_os = "macos"))]
mod overlay_host;

#[cfg(any(windows, target_os = "macos"))]
mod about;
#[cfg(any(windows, target_os = "macos"))]
mod answer;
#[cfg(any(windows, target_os = "macos"))]
mod indicator;
#[cfg(any(windows, target_os = "macos"))]
mod orb;
#[cfg(any(windows, target_os = "macos"))]
mod recorder_overlay;
#[cfg(any(windows, target_os = "macos"))]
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
#[cfg(any(windows, target_os = "macos"))]
use state::{Activity, Studio};
use widgets::*;

/// 按当前显示器可用工作区的逻辑尺寸计算首次打开的舒适窗口大小（与主分支 `desktop/window.rs` 一致）。
pub fn compute_initial_main_window_size(
    work_width_logical: f64,
    work_height_logical: f64,
) -> (f32, f32) {
    const MAIN_MIN_W: f64 = 400.0;
    const MAIN_MIN_H: f64 = 360.0;
    const PREF_MIN_W: f64 = 920.0;
    const PREF_MAX_W: f64 = 1120.0;
    const PREF_MIN_H: f64 = 620.0;
    const PREF_MAX_H: f64 = 760.0;
    const MARGIN: f64 = 48.0;
    let max_w = (work_width_logical - MARGIN).max(MAIN_MIN_W);
    let max_h = (work_height_logical - MARGIN).max(MAIN_MIN_H);
    let w = (work_width_logical * 0.72)
        .clamp(PREF_MIN_W, PREF_MAX_W)
        .min(max_w)
        .max(MAIN_MIN_W)
        .round() as f32;
    let h = (work_height_logical * 0.78)
        .clamp(PREF_MIN_H, PREF_MAX_H)
        .min(max_h)
        .max(MAIN_MIN_H)
        .round() as f32;
    (w, h)
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_default_size() -> Size<Points> {
    if let Some(d) = desk::displays().into_iter().find(|d| d.primary) {
        let work_w = d.visible_bounds.size.width.0 as f64;
        let work_h = d.visible_bounds.size.height.0 as f64;
        if work_w > 0.0 && work_h > 0.0 {
            let (w, h) = compute_initial_main_window_size(work_w, work_h);
            return size(px(w), px(h));
        }
    }
    size(px(1060.), px(720.))
}

#[cfg(target_os = "macos")]
fn set_macos_dock_visibility(visible: bool) {
    // AppKit NSApplication.setActivationPolicy 必须在主线程调用，禁止在引擎线程直接发送 ObjC 消息。
    let _ = nsh_core::element::run_on_main_thread(move || {
        use std::ffi::{c_char, c_void};
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {}
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            if cls.is_null() {
                return;
            }
            let send_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let send_policy: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) -> bool =
                std::mem::transmute(objc_msgSend as *const ());
            let app = send_obj(cls, sel_registerName(c"sharedApplication".as_ptr()));
            if !app.is_null() {
                // 0 = NSApplicationActivationPolicyRegular (显示 Dock 图标)
                // 1 = NSApplicationActivationPolicyAccessory (隐藏 Dock 图标，仅保留状态栏图标)
                let policy: isize = if visible { 0 } else { 1 };
                let _ = send_policy(
                    app,
                    sel_registerName(c"setActivationPolicy:".as_ptr()),
                    policy,
                );
            }
        }
    });
}

#[cfg(any(windows, target_os = "macos"))]
fn tray_icon_src() -> nsh_core::element::ImageSrc {
    // macOS 状态栏与 Windows 托盘底层均由 nsh 平台层按系统深浅色自动着色模板 SVG。
    #[cfg(target_os = "macos")]
    {
        nsh_core::element::ImageSrc::svg_markup(include_str!(
            "../../src-tauri/icons/source/tray-macos.svg"
        ))
    }
    #[cfg(windows)]
    {
        nsh_core::element::ImageSrc::svg_markup(include_str!(
            "../../src-tauri/icons/source/tray-windows-light.svg"
        ))
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn collect_sayit_paths<I, S>(args: I, cwd: &str) -> Vec<std::path::PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let base = (!cwd.trim().is_empty()).then(|| std::path::PathBuf::from(cwd));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in args {
        let mut path = std::path::PathBuf::from(raw.as_ref());
        if path.is_relative()
            && let Some(dir) = &base
        {
            path = dir.join(path);
        }
        let is_sayit = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("sayit"));
        if !is_sayit || !path.is_file() {
            continue;
        }
        let canon = std::fs::canonicalize(&path).unwrap_or(path);
        let dedup_key = if cfg!(windows) {
            canon.to_string_lossy().to_ascii_lowercase()
        } else {
            canon.to_string_lossy().into_owned()
        };
        if seen.insert(dedup_key) {
            out.push(canon);
        }
    }
    out
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_attributes() -> WindowAttributes {
    let mut attrs = WindowAttributes::default();
    let mut title = nsh_core::desktop::TitleBarOptions::default();
    title.style = nsh_core::desktop::TitleBarStyle::Hidden;
    title.height = Some(px(42.));
    attrs.title_bar = Some(title);
    attrs.transparent = Some(true);
    attrs.min_size = Some(Some(size(px(400.), px(360.))));
    attrs
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_window(s: Studio) {
    if s.preview {
        return;
    }
    #[cfg(target_os = "macos")]
    set_macos_dock_visibility(true);
    let attrs = studio_attributes();
    let window = desk::window()
        .id("studio")
        .title(move || {
            let loc = i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
            i18n::t_for(loc, "说吧！测试版").into_owned()
        })
        .default_size(studio_default_size())
        .restore_bounds(true)
        .attributes(attrs)
        .on_close_press(move |_| {
            // 关闭主窗口仅收起到托盘，绝不中断正在进行的实时字幕、会议录音或语音听写，
            // 同时复位快捷键录制态避免钩子继续吞键。
            #[cfg(windows)]
            crate::win_hotkey::set_capturing(false);
            #[cfg(target_os = "macos")]
            {
                crate::shortcuts::set_macos_capturing(false);
                set_macos_dock_visibility(false);
            }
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

#[cfg(any(windows, target_os = "macos"))]
mod delivery;
#[cfg(any(windows, target_os = "macos"))]
mod gestures;
#[cfg(any(windows, target_os = "macos"))]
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
    overlay_host::start();
    answer::attach(s);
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
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(1200))
        {
            return;
        }
        last_mic_scan.replace(Some(std::time::Instant::now()));
        if s.busy.get_untracked().is_some() {
            return;
        }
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
    // NSH 托盘 API 不提供右键菜单弹出前/悬停回调，后台空闲时按低频同步麦克风热插拔，仅在列表变化时更新菜单。
    spawn(async move {
        loop {
            nsh_core::prelude::timer(std::time::Duration::from_secs(30)).await;
            if s.exiting.get() {
                break;
            }
            refresh_tray_mics();
        }
    });
    effect(move || {
        if s.foreground.get() {
            refresh_tray_mics();
        }
    });
    let tray_state = computed(move || {
        let loc = i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
        let captions_running = s.busy.get() == Some((Page::Captions, Activity::Mic));
        let mode_locked = s.mode_locked();
        let (orb_enabled, polish, execution, mic) = s.prefs.with(|p| {
            (p.orb.enabled, p.polish, p.execution, p.mic.clone())
        });
        let mics = tray_mics.get();
        let installed = s.installed.get();
        let (model_updates, plugin_updates, app_updates) = s.prefs.with(|p| {
            let m = s.downloads.visible_update_count(p, installed);
            let pl = s.plugins.update_count(p);
            let app = usize::from(s.update_check.with(|u| {
                u.available
                    .as_ref()
                    .is_some_and(|rel| p.updater.ignored_app_version != rel.version)
            }));
            (m, pl, app)
        });
        (
            loc,
            captions_running,
            mode_locked,
            orb_enabled,
            polish,
            execution,
            mic,
            mics,
            (app_updates, model_updates, plugin_updates),
        )
    });
    effect(move || {
        use application::ExecutionMode;
        let (
            loc,
            captions_running,
            mode_locked,
            orb_enabled,
            polish,
            execution,
            mic,
            mics,
            (app_updates, model_updates, plugin_updates),
        ) = tray_state.get();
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
        let mut items = vec![
            desk::MenuItem::new(tr("打开说吧!", "開啟說吧!", "Open SayIt")).on_select(move || {
                refresh_tray_mics();
                studio_window(s);
            }),
        ];
        if app_updates + model_updates + plugin_updates > 0 {
            let mut parts: Vec<String> = Vec::new();
            if app_updates > 0 {
                parts.push(tr("软件", "軟體", "App"));
            }
            if model_updates > 0 {
                parts.push(match loc {
                    i18n::Locale::ZhHans => format!("{model_updates} 个模型"),
                    i18n::Locale::ZhHant => format!("{model_updates} 個模型"),
                    i18n::Locale::En => format!(
                        "{model_updates} {}",
                        if model_updates == 1 { "model" } else { "models" }
                    ),
                });
            }
            if plugin_updates > 0 {
                parts.push(match loc {
                    i18n::Locale::ZhHans => format!("{plugin_updates} 个插件"),
                    i18n::Locale::ZhHant => format!("{plugin_updates} 個外掛"),
                    i18n::Locale::En => format!(
                        "{plugin_updates} {}",
                        if plugin_updates == 1 { "plugin" } else { "plugins" }
                    ),
                });
            }
            let summary = parts.join(" + ");
            let label = match loc {
                i18n::Locale::ZhHans => format!("发现可用更新（{summary}）…"),
                i18n::Locale::ZhHant => format!("發現可用更新（{summary}）…"),
                i18n::Locale::En => format!("Updates Available ({summary})…"),
            };
            items.push(desk::MenuItem::new(label).on_select(move || {
                studio_window(s);
                s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
            }));
        }
        items.extend([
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
                .on_select(move || {
                    let blocked = s.prefs.with_untracked(|p| {
                        !p.polish
                            && p.execution == ExecutionMode::Cloud
                            && p.dictation_service().is_none()
                    });
                    if blocked {
                        studio_window(s);
                        s.message.set("纯云端模式下请先在「模型与服务」配置在线润色模型".into());
                        let _ = s.try_go(Page::Models);
                        return;
                    }
                    s.prefs.update(|p| p.polish = !p.polish);
                }),
            mode_menu,
            mic_menu,
            desk::MenuItem::separator(),
            desk::MenuItem::new(tr("转写录音…", "轉錄錄音…", "Transcribe Audio…"))
                .on_select(move || open_page(Page::Transcript)),
            desk::MenuItem::new(tr("历史记录", "歷史紀錄", "History")).on_select(move || {
                studio_window(s);
                workspace::show_history(s);
            }),
            desk::MenuItem::new(tr("设置…", "設定…", "Settings…"))
                .on_select(move || open_page(Page::Settings)),
            desk::MenuItem::separator(),
            desk::MenuItem::new(tr("退出说吧!", "結束說吧!", "Quit SayIt"))
                .on_select(move || s.quit()),
        ]);
        desk::set_tray(
            desk::tray()
                .icon(tray_icon_src())
                .tooltip(i18n::t_for(loc, "说吧！测试版").into_owned())
                .on_click(move |_| {
                    refresh_tray_mics();
                    studio_window(s);
                })
                .menu(items),
        );
    });
    desk::on_reopen(move || {
        refresh_tray_mics();
        studio_window(s);
    });
    spawn(async move {
        loop {
            let launch = next_second_instance().await;
            studio_window(s);
            let files = collect_sayit_paths(launch.args.iter().map(String::as_str), &launch.cwd);
            if !files.is_empty() {
                s.plugins.enqueue_inspect(s, files);
            }
        }
    });
    spawn(async move {
        loop {
            let opened = nsh_core::element::next_open_files().await;
            let files = collect_sayit_paths(opened.iter(), "");
            if !files.is_empty() {
                studio_window(s);
                s.plugins.enqueue_inspect(s, files);
            }
        }
    });
    if !startup::tray_only(s) {
        studio_window(s);
    } else {
        #[cfg(target_os = "macos")]
        set_macos_dock_visibility(false);
    }
    // 支持双击或命令行传入一个或多个 .sayit 插件/模型包自动打开安装预览（对齐主分支）。
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cli_sayit_files = collect_sayit_paths(std::env::args_os().skip(1), &cwd);
    if !cli_sayit_files.is_empty() {
        studio_window(s);
        s.plugins.enqueue_inspect(s, cli_sayit_files);
    }
    let desktop_caption = broadcast::route(s);
    orb::attach(s);
    orb_menu::attach(s);
    subtitle_overlay::attach(s, desktop_caption);
    recorder_overlay::attach(s);
    gestures::bind(s);
    #[cfg(target_os = "macos")]
    {
        static PERM_TX: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<u32>> =
            std::sync::OnceLock::new();
        let (perm_tx, mut perm_rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
        let _ = PERM_TX.set(perm_tx);
        macos_native::set_permission_granted_callback(|kind| {
            shortcuts::refresh_macos_after_permission();
            if let Some(tx) = PERM_TX.get() {
                let _ = tx.send(kind);
            }
        });
        spawn(async move {
            while perm_rx.recv().await.is_some() {
                if s.exiting.get() {
                    break;
                }
                let _ = s.recheck.try_update(|n| *n = n.wrapping_add(1));
            }
        });
    }
    cleanup(|| {
        indicator::finish(None);
        orb::shutdown();
        subtitle_overlay::hide();
        recorder_overlay::hide();
    });
    view()
        .child(settings_ext::context_debug_window(s))
        .child(dynamic(move || {
            let Some(fb) = s.pending_fallback.get() else {
                return view().into_element();
            };
            let t = widgets::theme();
            let mut attrs = WindowAttributes::default();
            let mut title = nsh_core::desktop::TitleBarOptions::default();
            title.style = nsh_core::desktop::TitleBarStyle::Hidden;
            title.height = Some(px(0.));
            attrs.title_bar = Some(title);
            attrs.level = Some(nsh_core::desktop::WindowLevel::Floating);
            attrs.resizable = Some(false);
            let err_msg = indicator::truncate_notice(&fb.error);
            desk::window()
                .id("dictation-raw-fallback")
                .title(i18n::t("听写失败").into_owned())
                .attributes(attrs)
                .default_size(size(px(460.), px(64.)))
                .open(true)
                .on_open_change(move |e| {
                    if !e.open {
                        s.pending_fallback.set(None);
                    }
                })
                .content(move || {
                    effect(move || {
                        if let Some(area) = desk::window_state()
                            .and_then(|w| w.display)
                            .and_then(desk::display)
                            .map(|d| d.bounds)
                        {
                            let w = 460.;
                            let h = 64.;
                            desk::current_window().set_bounds(nsh_core::desktop::WindowFrame {
                                x: Some(px(area.origin.x.0 + (area.size.width.0 - w) / 2.)),
                                y: Some(px((area.origin.y.0 + area.size.height.0 - h - 96.).max(area.origin.y.0 + 24.))),
                                width: Some(px(w)),
                                height: Some(px(h)),
                                animated: Some(false),
                            });
                        }
                    });
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .bg(rgb(t.overlay))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .child(
                            widgets::raw_line(err_msg.clone(), 12.5, t.err)
                                .flex_1()
                                .truncate(),
                        )
                        .child(
                            widgets::button("改用原文", true, move || s.apply_raw_fallback())
                                .h(px(28.)),
                        )
                        .child(
                            widgets::button("关闭", false, move || s.pending_fallback.set(None))
                                .h(px(28.)),
                        )
                })
                .into_element()
        }))
        .into_element()
}

#[cfg(any(windows, target_os = "macos"))]
mod orb_menu;
