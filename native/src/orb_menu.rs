//! 常驻悬浮球与手势待命球的跨平台原生菜单。
//! Windows（Direct2D）与 macOS（CoreGraphics / NSPanel）统一复用 `sayit_overlay_core::orb_menu::OrbMenu`；
//! 离屏截图测试辅助保留下方 NSH 面板视图。
use super::*;
use crate::application::{
    DEFAULT_ORB_SIZE_PERCENT, ORB_SIZE_PERCENT_MAX, ORB_SIZE_PERCENT_MIN, OrbAppearance,
};

mod native_d2d {
    use super::*;
    use crate::overlay_host as host;
    use sayit_overlay_core::{
        canvas::TextEngine,
        look::Look,
        orb_menu::{Command, OrbMenu, OrbMenuAction, OrbMenuView},
        spec::{OverlaySpec, Placement},
    };
    use std::sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    };

    static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<OrbMenuAction>> = OnceLock::new();
    static VISIBLE: AtomicBool = AtomicBool::new(false);
    thread_local! {
        static MENU_STUDIO: std::cell::Cell<Option<Studio>> = const { std::cell::Cell::new(None) };
    }

    pub(crate) struct OrbMenuWindow;
    impl OverlaySpec for OrbMenuWindow {
        const NAME: &'static str = "sayit-nsh-orb-menu";
        const TITLE: &'static str = crate::identity::TITLE_ORB_MENU;
        const PLACEMENT: Placement = Placement::Free;
        const CLICK_THROUGH: bool = false;
        const FOCUSABLE: bool = true;
        type Command = Command;
        type Action = OrbMenuAction;
        type Model<T: TextEngine + 'static> = OrbMenu;
        fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> OrbMenu {
            OrbMenu::new(dpi, look)
        }
        fn dispatch(action: OrbMenuAction) {
            if let Some(tx) = ACTIONS.get() {
                let _ = tx.send(action);
            }
        }
    }

    pub(crate) fn view_for(s: Studio, error: Option<String>) -> OrbMenuView {
        s.prefs.with_untracked(|p| OrbMenuView {
            size_percent: p.orb.size.clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX) as u16,
            size_range: (ORB_SIZE_PERCENT_MIN as u16, ORB_SIZE_PERCENT_MAX as u16),
            opacity: p.orb.opacity.clamp(40, 100) as u8,
            opacity_range: (40, 100),
            auto_enter: p.orb.auto_enter,
            execution_mode: crate::orb::execution_mode_to_orb(p.execution),
            error,
        })
    }

    pub(crate) fn hide_menu(s: Option<Studio>) {
        if VISIBLE.swap(false, Ordering::AcqRel) {
            host::post_if_started::<OrbMenuWindow>(Command::Hide);
        }
        if let Some(studio) = s.or_else(|| MENU_STUDIO.with(|c| c.get())) {
            let _ = studio.orb_menu.try_set(false);
        }
    }

    pub(crate) fn open_menu(s: Studio) {
        if s.preview || s.exiting.get() {
            return;
        }
        let Some((orb, work)) = crate::orb::current_rect_and_work() else {
            return;
        };
        let view = view_for(s, None);
        VISIBLE.store(true, Ordering::Release);
        s.orb_menu.set(true);
        host::post::<OrbMenuWindow>(Command::Show {
            view,
            orb,
            work,
            focus: true,
        });
    }

    pub(crate) fn attach(s: Studio) {
        if s.preview {
            return;
        }
        MENU_STUDIO.with(|c| c.set(Some(s)));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = ACTIONS.set(tx);
        spawn(async move {
            let mut preview_view: Option<OrbMenuView> = None;
            while let Some(action) = rx.recv().await {
                if s.exiting.get() {
                    continue;
                }
                if crate::developer::is_orb_menu_preview() {
                    let cur = preview_view.get_or_insert_with(|| view_for(s, None));
                    match action {
                        OrbMenuAction::SetSize(size) => {
                            cur.size_percent =
                                i32::from(size).clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX) as u16;
                            host::post_if_started::<OrbMenuWindow>(Command::Update(cur.clone()));
                        }
                        OrbMenuAction::SetOpacity(opacity) => {
                            cur.opacity = i32::from(opacity).clamp(40, 100) as u8;
                            host::post_if_started::<OrbMenuWindow>(Command::Update(cur.clone()));
                        }
                        OrbMenuAction::ResetDisplay => {
                            cur.size_percent = DEFAULT_ORB_SIZE_PERCENT as u16;
                            cur.opacity = 100;
                            host::post_if_started::<OrbMenuWindow>(Command::Update(cur.clone()));
                        }
                        OrbMenuAction::SetAutoEnter(enabled) => {
                            cur.auto_enter = enabled;
                            host::post_if_started::<OrbMenuWindow>(Command::Update(cur.clone()));
                        }
                        OrbMenuAction::Close | OrbMenuAction::Focused(false) => {
                            preview_view = None;
                            crate::developer::clear_orb_menu_preview();
                            host::post_if_started::<OrbMenuWindow>(Command::Hide);
                        }
                        _ => {}
                    }
                    continue;
                }
                preview_view = None;
                match action {
                    OrbMenuAction::SetSize(size) => {
                        let clamped = i32::from(size).clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX);
                        s.prefs.update(|p| p.orb.size = clamped);
                    }
                    OrbMenuAction::SetOpacity(opacity) => {
                        let clamped = i32::from(opacity).clamp(40, 100);
                        s.prefs.update(|p| p.orb.opacity = clamped);
                    }
                    OrbMenuAction::ResetDisplay => {
                        s.prefs.update(|p| {
                            p.orb.size = DEFAULT_ORB_SIZE_PERCENT;
                            p.orb.opacity = 100;
                        });
                    }
                    OrbMenuAction::SetAutoEnter(enabled) => {
                        s.prefs.update(|p| p.orb.auto_enter = enabled);
                    }
                    OrbMenuAction::SetExecutionMode(mode) => {
                        let next = crate::orb::execution_mode_from_orb(mode);
                        if s.mode_switch_locked() {
                            if VISIBLE.load(Ordering::Acquire) {
                                host::post_if_started::<OrbMenuWindow>(Command::Update(view_for(
                                    s,
                                    Some(
                                        crate::i18n::t("当前任务进行中，暂无法切换运行模式")
                                            .into_owned(),
                                    ),
                                )));
                            }
                        } else if s.prefs.with_untracked(|p| p.execution) != next {
                            s.switch_execution(next);
                        }
                    }
                    OrbMenuAction::OpenMainWindow => {
                        hide_menu(Some(s));
                        crate::studio_window(s);
                    }
                    OrbMenuAction::DisableOrb => {
                        if crate::orb::is_session_active() {
                            if VISIBLE.load(Ordering::Acquire) {
                                host::post_if_started::<OrbMenuWindow>(Command::Update(view_for(
                                    s,
                                    Some(
                                        crate::i18n::t("当前听写进行中，请先结束当前任务再关闭悬浮球")
                                            .into_owned(),
                                    ),
                                )));
                            }
                            continue;
                        }
                        hide_menu(Some(s));
                        s.prefs.update(|p| p.orb.enabled = false);
                        crate::orb::shutdown();
                    }
                    OrbMenuAction::Close | OrbMenuAction::Focused(false) => {
                        hide_menu(Some(s));
                    }
                    OrbMenuAction::Focused(true) => {}
                }
            }
        });
        let snapshot = computed(move || {
            let open = s.orb_menu.get();
            s.prefs.with(|p| {
                (
                    open,
                    p.orb.size,
                    p.orb.opacity,
                    p.orb.auto_enter,
                    p.execution,
                    p.ui_locale.clone(),
                    p.colors,
                )
            })
        });
        effect(move || {
            let (open, _, _, _, _, loc, _) = snapshot.get();
            if open && VISIBLE.load(Ordering::Acquire) {
                crate::i18n::set_active(crate::i18n::resolve(&loc));
                host::post_if_started::<OrbMenuWindow>(Command::Update(view_for(s, None)));
            }
        });
        cleanup(move || hide_menu(Some(s)));
    }
}

pub(crate) use native_d2d::{OrbMenuWindow, view_for as menu_view_for};

pub(crate) fn attach(s: Studio) {
    native_d2d::attach(s);
}

pub(crate) fn hide() {
    native_d2d::hide_menu(None);
}

pub(super) fn open(s: Studio) {
    native_d2d::open_menu(s);
}

#[cfg(any(windows, test))]
const WIDTH: f32 = 280.;
#[cfg(any(windows, test))]
const HEIGHT: f32 = 448.;
#[cfg(test)]
const GAP: f32 = 8.;

#[cfg(test)]
fn position(orb: Bounds<Points>, work: Bounds<Points>) -> Point<Points> {
    let right = orb.origin.x.0 + orb.size.width.0 + GAP;
    let max_x = work.origin.x.0 + work.size.width.0 - WIDTH;
    let max_y = work.origin.y.0 + work.size.height.0 - HEIGHT;
    let x = if right <= max_x {
        right
    } else {
        orb.origin.x.0 - WIDTH - GAP
    };
    let y = orb.origin.y.0 + (orb.size.height.0 - HEIGHT) / 2.;
    point(
        px(x.min(max_x).max(work.origin.x.0)),
        px(y.min(max_y).max(work.origin.y.0)),
    )
}

#[cfg(windows)]
fn menu_item(
    name: &'static str,
    hint: &'static str,
    path: &'static str,
    color: u32,
    click: impl Fn() + 'static,
) -> View {
    let t = theme();
    action(name, click)
        .min_h(px(44.))
        .py(px(6.))
        .justify_start()
        .gap(px(10.))
        .px(px(8.))
        .mx(px(-6.))
        .child(glyph(path, color, 16.))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .child(line(name, 13., color).font_weight(FontWeight::MEDIUM))
                .child(line(hint, 11., t.muted).truncate()),
        )
}

#[cfg(windows)]
pub(super) fn body(
    s: Studio,
    close: impl Fn() + Copy + 'static,
    hide: impl Fn() + 'static,
) -> View {
    let t = theme();
    let defaults = OrbAppearance::default();
    let auto = view()
        .h(px(36.))
        .flex_none()
        .flex_row()
        .justify_between()
        .items_center()
        .child(view().child(line("自动回车", 13., t.fg)).child(line(
            "识别完成后自动发送",
            11.,
            t.muted,
        )))
        .child(switch(
            "自动回车",
            move || s.prefs.with(|p| p.orb.auto_enter),
            move || s.prefs.update(|p| p.orb.auto_enter = !p.orb.auto_enter),
        ));
    let run_mode = view()
        .flex_none()
        .gap(px(6.))
        .child(line("运行模式", 12., t.muted))
        .child(
            segments(
                &["自定义", "纯本地", "纯云端"],
                move || match s.prefs.with(|p| p.execution) {
                    application::ExecutionMode::Custom => 0,
                    application::ExecutionMode::Local => 1,
                    application::ExecutionMode::Cloud => 2,
                },
                move |idx| {
                    if !s.mode_switch_locked() {
                        s.switch_execution(match idx {
                            1 => application::ExecutionMode::Local,
                            2 => application::ExecutionMode::Cloud,
                            _ => application::ExecutionMode::Custom,
                        });
                    }
                },
            )
            .w_full(),
        );
    view()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .flex_none()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(t.overlay_bg())
        .p(px(13.))
        .overflow_hidden()
        .child(
            view()
                .h(px(26.))
                .flex_row()
                .items_center()
                .justify_between()
                .child(line("悬浮球设置", 14., t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(tool("关闭", CLOSE, close).w(px(26.)).h(px(26.))),
        )
        .child(
            panels::orb_slider(
                "大小",
                (ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX, 1),
                defaults.size,
                move || s.prefs.with(|p| p.orb.size),
                move |n| s.prefs.update(|p| p.orb.size = n),
            )
            .mt(px(12.)),
        )
        .child(
            panels::orb_slider(
                "不透明度",
                (40, 100, 1),
                defaults.opacity,
                move || s.prefs.with(|p| p.orb.opacity),
                move |n| s.prefs.update(|p| p.orb.opacity = n),
            )
            .mt(px(12.)),
        )
        .child(auto.mt(px(12.)))
        .child(run_mode.mt(px(10.)))
        .child(view().h(px(1.)).mt(px(12.)).mb(px(8.)).bg(rgb(t.line)))
        .child(
            view()
                .gap(px(2.))
                .child(menu_item(
                    "打开软件主界面",
                    "管理快捷键、模型与历史记录",
                    "M4 4h16v16H4zM4 9h16M9 9v11",
                    t.fg,
                    move || {
                        close();
                        studio_window(s)
                    },
                ))
                .child(menu_item(
                    "恢复大小与不透明度",
                    "还原悬浮球默认尺寸和透明度",
                    "M3 5v6h6M3.5 11A9 9 0 1 1 6 18",
                    t.fg,
                    move || {
                        s.prefs.update(|p| {
                            p.orb.size = defaults.size;
                            p.orb.opacity = defaults.opacity;
                        })
                    },
                ))
                .child(menu_item(
                    "关闭悬浮球",
                    "可在主界面重新开启",
                    "M12 2v10M6 5a9 9 0 1 0 12 0",
                    t.err,
                    move || {
                        close();
                        hide();
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orb_menu_fits_secondary_display_at_outer_edge() {
        let work = Bounds {
            origin: point(px(-1280.), px(0.)),
            size: size(px(1280.), px(720.)),
        };
        let orb = Bounds {
            origin: point(px(-60.), px(660.)),
            size: size(px(60.), px(60.)),
        };
        assert_eq!(position(orb, work), point(px(-348.), px(272.)));
    }
}
