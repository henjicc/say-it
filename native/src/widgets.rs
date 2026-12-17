use crate::application::Page;
use nsh_core::{
    element::{ImageSrc, input},
    prelude::*,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub stage: u32,
    pub surface: u32,
    pub hover: u32,
    pub fg: u32,
    pub muted: u32,
    pub line: u32,
    pub accent: u32,
    pub soft: u32,
    pub track: u32,
}
pub const BLUE: u32 = 0x2563eb;
pub const RED: u32 = 0xd03e48;
pub const PAD: f32 = 24.;
pub fn theme() -> Theme {
    if dark() {
        Theme {
            bg: 0x121212,
            stage: 0x0e0e0e,
            surface: 0x1b1b1b,
            hover: 0x262626,
            fg: 0xf0f0f0,
            muted: 0xaaaaaa,
            line: 0x292929,
            accent: 0x88b5ff,
            soft: 0x18253c,
            track: 0x585858,
        }
    } else {
        Theme {
            bg: 0xf8f9fb,
            stage: 0xeff1f5,
            surface: 0xffffff,
            hover: 0xe9ecf1,
            fg: 0x111827,
            muted: 0x526074,
            line: 0xdfe3ea,
            accent: 0x1f57c4,
            soft: 0xe2ecff,
            track: 0x9da7b7,
        }
    }
}
pub fn line(label: impl Into<String>, font: f32, color: u32) -> Text {
    text(label.into())
        .text_size(px(font))
        .text_color(rgb(color))
}
pub fn heading(label: &str) -> Text {
    line(label, 18., theme().fg).font_weight(FontWeight::SEMIBOLD)
}
pub fn group(label: &str) -> View {
    view()
        .pt(px(12.))
        .pb(px(4.))
        .child(line(label, 12., theme().muted).font_weight(FontWeight::SEMIBOLD))
}
pub fn action(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px(px(11.))
        .h(px(30.))
        .rounded(px(6.))
        .window_drag(false)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(label.to_owned())
        .cursor_pointer()
        .hover(move |v| v.bg(rgb(t.hover)))
        .focus_visible(move |v| v.bg(rgb(t.soft)))
        .on_press(move || f())
}
pub fn button(label: &str, primary: bool, f: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, f)
        .when(primary, |v| {
            v.bg(rgb(BLUE))
                .hover(|v| v.bg(rgb(0x1c51c9)))
                .focus_visible(|v| v.bg(rgb(0x1745b6)))
        })
        .child(
            line(label, 13., if primary { 0xffffff } else { t.accent })
                .font_weight(FontWeight::MEDIUM),
        )
}
pub fn row(label: &str, control: impl IntoElement) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .min_h(px(46.))
        .rounded(px(6.))
        .hover(move |v| v.bg(rgb(t.hover)))
        .child(line(label, 13.5, t.fg))
        .child(control)
}
pub fn toggle(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    flip: impl Fn() + 'static,
) -> View {
    let t = theme();
    row(
        label,
        action(label, flip).px(px(0.)).child(dynamic(move || {
            let active = checked();
            view()
                .w(px(34.))
                .h(px(20.))
                .rounded_full()
                .p(px(3.))
                .flex_row()
                .when(active, |v| v.justify_end())
                .bg(rgb(if active { BLUE } else { t.track }))
                .child(
                    view()
                        .w(px(14.))
                        .h(px(14.))
                        .bg(rgb(0xffffff))
                        .rounded_full(),
                )
        })),
    )
}
pub fn segments(names: &[&str], index: usize, set: impl Fn(usize) + 'static) -> View {
    let t = theme();
    let set = std::rc::Rc::new(set);
    view()
        .flex_row()
        .bg(rgb(t.line))
        .rounded(px(7.))
        .p(px(2.))
        .children(names.iter().enumerate().map(|(i, name)| {
            let set = set.clone();
            action(name, move || set(i))
                .flex_1()
                .h(px(28.))
                .px(px(10.))
                .rounded(px(5.))
                .when(i == index, |v| v.bg(rgb(t.surface)))
                .child(
                    line(*name, 12.5, if i == index { t.fg } else { t.muted })
                        .font_weight(FontWeight::MEDIUM),
                )
        }))
}

pub fn editor(
    label: &str,
    placeholder: &str,
    height: f32,
    read: impl Fn() -> String + 'static,
    write: impl Fn(&str) + 'static,
) -> Input {
    let t = theme();
    input()
        .label(label.to_owned())
        .value(read)
        .on_change(move |value: &str| write(value))
        .multiline(height > 40.)
        .placeholder(placeholder.to_owned())
        .text_size(px(14.))
        .text_color(rgb(t.fg))
        .h(px(height))
        .bg(rgb(t.surface))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.line))
        .p(px(10.))
        .focus_visible(move |v| v.border_color(rgb(t.accent)))
}

pub fn icon(page: Page, color: u32, size: f32) -> impl IntoElement {
    let path = match page {
        Page::Dictation => "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0z M5 10v2a7 7 0 0 0 14 0v-2 M12 19v3",
        Page::Captions => {
            "M5 4h14q3 0 3 3v10q0 3-3 3H5q-3 0-3-3V7q0-3 3-3 M6 12h1m4 0h7M6 16h7m4 0h1"
        }
        Page::Transcript => "M5 3h9l5 5v13H5z M14 3v6h5 M8 14v2m4-4v6m4-4v2",
        Page::Assistant => "M10 4q1 8 9 9-8 1-9 9-1-8-8-9 7-1 8-9z M18 2v6m-3-3h6",
        Page::Models => "M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5M12 12v10M7 5l9 5",
        Page::Lexicon => {
            "M5 5a3 3 0 0 1 3-3h11v20H8a3 3 0 0 1-3-3zM5 19a3 3 0 0 1 3-3h11M10 2v9l3-2 3 2V2"
        }
        Page::History => "M3 4v6h6M3 10a9 9 0 1 1 1 7M12 7v6l3 2",
        Page::Settings => {
            "M3 6h4m4 0h10M3 12h11m4 0h3M3 18h6m4 0h8M7 4h4v4H7zM14 10h4v4h-4zM9 16h4v4H9z"
        }
    };
    let src = ImageSrc::svg_markup(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#{color:06x}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"##
    ));
    svg(src).w(px(size)).h(px(size))
}
