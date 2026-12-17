use nsh_core::prelude::*;

pub const ID: &str = "com.henjicc.sayit.nshbeta";
pub mod application;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/cancellation.rs"]
pub mod cancellation;
#[cfg(any(windows, target_os = "macos"))]
pub mod engine;

#[cfg(any(windows, target_os = "macos"))]
mod demo;
#[cfg(any(windows, target_os = "ios", target_os = "android"))]
mod mobile;
#[cfg(any(windows, target_os = "macos"))]
mod panels;
#[cfg(any(windows, target_os = "macos"))]
mod picker;
mod settings;
#[cfg(any(windows, target_os = "macos"))]
mod state;
mod widgets;

#[cfg(any(windows, target_os = "macos"))]
mod workspace;
use application::{Layout, Page};
use nsh_core::{
    desktop::{QuitMode, WindowAttributes, WindowKind, WindowLevel},
    element::desktop as desk,
};
#[cfg(any(windows, target_os = "macos"))]
use state::{Activity, Studio};
use widgets::*;

#[cfg(any(windows, target_os = "macos"))]
fn studio_window(s: Studio) {
    let mut attrs = WindowAttributes::default();
    let mut title = nsh_core::desktop::TitleBarOptions::default();
    title.style = nsh_core::desktop::TitleBarStyle::Hidden;
    title.height = Some(px(42.));
    attrs.title_bar = Some(title);
    attrs.min_size = Some(Some(size(px(360.), px(360.))));
    let window = desk::window()
        .id("studio")
        .title("说吧！测试版")
        .default_size(size(px(1060.), px(720.)))
        .restore_bounds(true)
        .attributes(attrs)
        .on_close_press(move |_| {
            if matches!(s.busy.get_untracked(), Some((_, Activity::Mic))) {
                s.stop()
            }
        })
        .content(move || workspace::workspace(s));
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
            s.go(Page::Dictation);
            studio_window(s);
            s.start(Page::Dictation, engine::Source::Microphone)
        }
    }
}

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
    effect(move || {
        if s.global_key.get() {
            let answer = desk::register_global_shortcut("mod+shift+d", move || toggle_dictation(s));
            spawn(async move {
                if !answer.await {
                    s.global_key.set(false);
                    s.message
                        .set("全局听写快捷键不可用，可能已被其他程序占用".into());
                }
            });
        }
    });
    desk::set_quit_mode(QuitMode::Explicit);
    desk::set_tray(
        desk::tray()
            .tooltip("说吧！测试版")
            .on_click(move |_| studio_window(s))
            .menu([
                desk::MenuItem::new("打开测试版").on_select(move || studio_window(s)),
                desk::MenuItem::new("开始或结束听写").on_select(move || toggle_dictation(s)),
                desk::MenuItem::separator(),
                desk::MenuItem::new("退出测试版").on_select(move || s.quit()),
            ]),
    );
    desk::on_reopen(move || studio_window(s));
    spawn(async move {
        loop {
            next_second_instance().await;
            studio_window(s);
        }
    });
    if !std::env::args_os().any(|arg| arg == "--tray") {
        studio_window(s);
    }
    let mut panel = WindowAttributes::default();
    panel.level = Some(WindowLevel::Floating);
    let caption = desk::window()
        .id("captions")
        .title("实时字幕 · 测试版")
        .kind(WindowKind::Panel)
        .attributes(panel.clone())
        .default_size(size(px(720.), px(118.)))
        .open(s.floating)
        .restore_bounds(true)
        .on_open_change(move |e| s.floating.set(e.open))
        .content(move || dynamic(move || workspace::caption(s)));
    let mut bar = nsh_core::desktop::TitleBarOptions::default();
    bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
    panel.title_bar = Some(bar);
    panel.transparent = Some(true);
    panel.activate = Some(false);
    panel.resizable = Some(false);
    let orb = desk::window()
        .id("orb")
        .title("说吧！悬浮球 · 测试版")
        .kind(WindowKind::Panel)
        .attributes(panel)
        .default_size(size(px(56.), px(56.)))
        .open(s.orb)
        .restore_bounds(true)
        .on_open_change(move |e| s.orb.set(e.open))
        .content(move || {
            dynamic(move || {
                let active = matches!(s.busy.get(), Some((Page::Dictation, Activity::Mic)));
                action("开始或结束听写", move || toggle_dictation(s))
                    .w(px(48.))
                    .h(px(48.))
                    .rounded_full()
                    .window_drag(true)
                    .bg(rgb(if active { RED } else { BLUE }))
                    .hover(|v| v.bg(rgb(0x194aae)))
                    .child(icon(Page::Dictation, 0xffffff, 22.))
            })
        });
    view().child(caption).child(orb).into_element()
}
