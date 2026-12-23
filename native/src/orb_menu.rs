//! 常驻悬浮球与手势待命球的原生菜单。坐标单位为当前显示器的逻辑点。
use super::*;
use crate::application::{ORB_SIZE_PERCENT_MAX, ORB_SIZE_PERCENT_MIN, OrbAppearance};

const WIDTH: f32 = 280.;
const HEIGHT: f32 = 412.;
const GAP: f32 = 8.;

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

pub(super) fn open(s: Studio) {
    if s.preview || s.orb_menu.get_untracked() {
        return;
    }
    let source = desk::current_window();
    let Some(w) = source.state() else {
        return;
    };
    let Some(display) = w.display.and_then(desk::display) else {
        return;
    };
    let mut attrs = WindowAttributes::default();
    let mut bar = nsh_core::desktop::TitleBarOptions::default();
    bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
    attrs.title_bar = Some(bar);
    attrs.transparent = Some(true);
    attrs.resizable = Some(false);
    attrs.activate = Some(true);
    attrs.level = Some(WindowLevel::Floating);
    let menu = desk::window()
        .id("orb-settings")
        .title(i18n::t("悬浮球设置").into_owned())
        .kind(WindowKind::Panel)
        .attributes(attrs)
        .default_size(size(px(WIDTH), px(HEIGHT)))
        .default_position(nsh_core::desktop::WindowPosition::At(position(
            w.bounds,
            display.visible_bounds,
        )))
        .content(move || {
            let window = desk::current_window();
            let blur = window.clone();
            window.on_focus_change(move |focused| {
                if !focused {
                    blur.close()
                }
            });
            on_key("escape", move |_| window.close());
            cleanup(move || {
                s.orb_menu.try_set(false);
            });
            let owner = source.clone();
            entrance(
                body(
                    s,
                    || desk::current_window().close(),
                    move || {
                        s.prefs.update(|p| p.orb.enabled = false);
                        owner.close();
                    },
                ),
                0.,
            )
        });
    s.orb_menu.set(true);
    if desk::open_window(menu).is_none() {
        s.orb_menu.set(false);
        s.message.set("无法打开悬浮球设置".into());
    }
}

fn menu_item(
    name: &'static str,
    path: &'static str,
    color: u32,
    click: impl Fn() + 'static,
) -> View {
    action(name, click)
        .h(px(36.))
        .justify_start()
        .gap(px(9.))
        .px(px(6.))
        .mx(px(-6.))
        .child(glyph(path, color, 16.))
        .child(line(name, 13., color))
}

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
        .items_center();
    #[cfg(windows)]
    let auto = auto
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
    #[cfg(not(windows))]
    let auto = auto
        .child(line("自动回车", 13., t.muted))
        .child(line("仅限 Windows", 12., t.muted));
    view()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .flex_none()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.overlay))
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
            view()
                .mt(px(12.))
                .h(px(52.))
                .justify_between()
                .child(line("运行模式", 13., t.fg))
                .child(
                    panels::execution_segments(s)
                        .h(px(28.))
                        .disabled(move || s.mode_locked()),
                ),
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
        .child(view().h(px(1.)).mt(px(12.)).mb(px(9.)).bg(rgb(t.line)))
        .child(
            view()
                .gap(px(2.))
                .child(menu_item(
                    "打开软件主界面",
                    "M4 4h16v16H4zM4 9h16M9 9v11",
                    t.fg,
                    move || {
                        close();
                        studio_window(s)
                    },
                ))
                .child(menu_item(
                    "恢复大小与不透明度",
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
                    "M12 2v10M6 5a9 9 0 1 0 12 0",
                    RED,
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
        assert_eq!(position(orb, work), point(px(-348.), px(308.)));
    }
}
