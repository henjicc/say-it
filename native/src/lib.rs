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
#[cfg(any(windows, target_os = "macos"))]
mod audio_dsp;
#[cfg(any(windows, target_os = "macos"))]
mod benchmark;
#[cfg(any(windows, target_os = "macos"))]
mod broadcast;
#[cfg(windows)]
mod capslock;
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
    desktop::{QuitMode, WindowAttributes, WindowKind, WindowLevel},
    element::desktop as desk,
};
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
            if matches!(
                s.busy.get_untracked(),
                Some((_, Activity::Mic | Activity::Preparing))
            ) {
                s.stop()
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
    let tray_locale = computed(move || i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone())));
    effect(move || {
        let loc = tray_locale.get();
        i18n::set_active(loc);
        desk::set_tray(
            desk::tray()
                .tooltip(i18n::t_for(loc, "说吧！测试版").into_owned())
                .on_click(move |_| studio_window(s))
                .menu([
                    desk::MenuItem::new(i18n::t_for(loc, "打开测试版").into_owned())
                        .on_select(move || studio_window(s)),
                    desk::MenuItem::new(i18n::t_for(loc, "开始或结束听写").into_owned())
                        .on_select(move || toggle_dictation(s)),
                    desk::MenuItem::separator(),
                    desk::MenuItem::new(i18n::t_for(loc, "退出测试版").into_owned())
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
    let mut panel = WindowAttributes::default();
    panel.level = Some(WindowLevel::Floating);
    let mut bar = nsh_core::desktop::TitleBarOptions::default();
    bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
    panel.title_bar = Some(bar);
    panel.transparent = Some(true);
    panel.activate = Some(false);
    panel.resizable = Some(false);
    let desktop_caption = broadcast::route(s);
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
    #[cfg(windows)]
    {
        panel.focusable = Some(false);
    }
    #[cfg(windows)]
    let indicator = {
        let mut attrs = panel.clone();
        attrs.min_size = Some(Some(size(px(96.), px(32.))));
        attrs.max_size = attrs.min_size;
        let position = desk::displays()
            .into_iter()
            .find(|d| d.primary)
            .map(|d| {
                let b = d.visible_bounds;
                nsh_core::desktop::WindowPosition::At(point(
                    b.origin.x + px((b.size.width.0 - 96.) / 2.),
                    b.origin.y + px(b.size.height.0 - 80.),
                ))
            })
            .unwrap_or(nsh_core::desktop::WindowPosition::Center);
        desk::window()
            .id("dictation-indicator")
            .title(i18n::t("听写 · 测试版").into_owned())
            .kind(WindowKind::Panel)
            .attributes(attrs)
            .default_size(size(px(96.), px(32.)))
            .default_position(position)
            .open(move || s.output.get().is_some())
            .on_open_change(move |e| {
                if !e.open && s.output.get_untracked().is_some() {
                    s.stop()
                }
            })
            .content(move || delivery::capsule(s))
    };
    #[cfg(windows)]
    gestures::bind(s, panel.clone());
    let orb = desk::window()
        .id("orb")
        .title(i18n::t("说吧！悬浮球 · 测试版").into_owned())
        .kind(WindowKind::Panel)
        .attributes(panel)
        .default_size(size(px(56.), px(56.)))
        .open(s.orb)
        .restore_bounds(true)
        .on_open_change(move |e| s.orb.set(e.open))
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
                    #[cfg(windows)]
                    if s.busy.get_untracked().is_none() {
                        if let Some(target) = delivery::Target::foreground() {
                            delivery::start_external(s, target, delivery::Origin::Orb);
                            return;
                        }
                    }
                    toggle_dictation(s)
                })
            })
        });
    let windows = view();
    #[cfg(windows)]
    let windows = windows.child(indicator);
    windows
        .child(caption)
        .child(recorder)
        .child(orb)
        .into_element()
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
