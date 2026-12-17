//! 下拉层跟随触发按钮，所在的滚动区只参与按钮本身的排版。
use super::*;
use nsh_core::{
    TransformOrigin,
    element::input,
    overlay::{Align, Placement},
};

#[derive(Clone, Copy, PartialEq)]
struct Position {
    width: f32,
    limit: f32,
    up: bool,
}

fn position(top: f32, bottom: f32, height: f32, search: bool) -> (bool, f32) {
    let below = (height - bottom - 14.).max(0.);
    let above = (top - 14.).max(0.);
    let (preferred, min) = if search { (366., 154.) } else { (312., 110.) };
    let up = below < min && above > below;
    (up, if up { above } else { below }.min(preferred))
}

fn label(value: &str) -> &str {
    if value.is_empty() {
        "系统默认"
    } else {
        value
    }
}

fn matches(entries: &[String], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter_map(|(i, v)| label(v).to_lowercase().contains(&needle).then_some(i))
        .collect()
}

pub fn dropdown(
    s: Studio,
    name: &'static str,
    read: impl Fn() -> String + 'static,
    load: impl Fn() -> Result<Vec<String>, String> + Copy + 'static,
    choose: impl Fn(String) + Copy + 'static,
) -> View {
    let t = theme();
    let anchor = element_ref();
    let selected = computed(read);
    let entries = signal(Vec::<String>::new());
    let opened = signal(false);
    let place = signal(None::<Position>);
    let query = signal(String::new());
    let visible = computed(move || entries.with(|items| matches(items, &query.get())));
    let searchable =
        computed(move || entries.with(|items| items.iter().filter(|v| !v.is_empty()).count() > 5));
    let open = move || match load() {
        Ok(items) => {
            entries.set(items);
            query.set(String::new());
            opened.set(true);
        }
        Err(e) => s.message.set(e),
    };
    let close = move || opened.set(false);
    let toggle = move || {
        if opened.get_untracked() {
            close()
        } else {
            open()
        }
    };
    let commit = move |i: usize| {
        choose(entries.with_untracked(|items| items[i].clone()));
        close();
        anchor.focus();
    };
    let down = move |e: &KeyEvent| {
        let forward = match e.key.as_ref() {
            "ArrowDown" => true,
            "ArrowUp" => false,
            _ => return,
        };
        if !opened.get_untracked() {
            open();
            return;
        }
        let ids = visible.get_untracked();
        if ids.is_empty() {
            return;
        }
        let current = selected.get_untracked();
        let i = entries.with_untracked(|items| ids.iter().position(|&i| items[i] == current));
        let next = match i {
            None => 0,
            Some(i) if forward => (i + 1) % ids.len(),
            Some(i) => (i + ids.len() - 1) % ids.len(),
        };
        choose(entries.with_untracked(|items| items[ids[next]].clone()));
    };
    let size_menu = move || {
        let height = window().height.0;
        let search = searchable.get();
        let font = format!("13px {FONT}");
        let natural = entries.with(|items| {
            items
                .iter()
                .map(|v| measure_text(&font, label(v)).0.ceil() + 48.)
                .fold(0., f32::max)
        });
        spawn(async move {
            if let Some(m) = anchor.measure().await {
                if !opened.get_untracked() {
                    return;
                }
                let (up, limit) = position(
                    m.page.y.0,
                    m.page.y.0 + m.frame.size.height.0,
                    height,
                    search,
                );
                let width = natural
                    .min(m.page.x.0 + m.frame.size.width.0 - 8.)
                    .max(m.frame.size.width.0);
                place.set(Some(Position { width, limit, up }));
            }
        });
    };
    effect(move || {
        if opened.get() {
            size_menu()
        } else if place.get_untracked().is_some() {
            let ms = duration(115.);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if !opened.get_untracked() {
                    place.set(None)
                }
            });
        }
    });
    effect(move || {
        if !s.preview && opened.get() && desk::window_state().is_some_and(|w| !w.focused) {
            close()
        }
    });
    let trigger = action(name, toggle)
        .element_ref(&anchor)
        .role(AccessibilityRole::Combobox)
        .accessibility_state(move || AccessibilityState {
            expanded: Some(opened.get()),
            has_popup: true,
            ..Default::default()
        })
        .on_key_down(down)
        .on_layout(move |_: &Bounds<Points>| {
            if opened.get_untracked() {
                size_menu()
            }
        })
        .gap(px(12.))
        .px(px(12.))
        .max_w(relative(0.68))
        .border_1()
        .bg(move || -> AdaptiveColor {
            if opened.get() {
                rgb(t.well).into()
            } else {
                rgba(0).into()
            }
        })
        .border_color(move || -> AdaptiveColor {
            if opened.get() {
                rgb(t.line).into()
            } else {
                rgba(0).into()
            }
        })
        .hover(move |v| v.bg(rgb(t.well)).border_color(rgb(t.line)))
        .child(
            text(move || selected.with(|v| label(v).to_owned()))
                .font_family(FONT)
                .text_size(px(13.))
                .text_color(rgb(t.fg))
                .min_w(px(0.))
                .truncate(),
        )
        .child(
            view()
                .flex_none()
                .transition_transform()
                .duration(duration(200.))
                .rotate(move || deg(if opened.get() { 180. } else { 0. }))
                .child(glyph(DOWN, t.muted, 16.)),
        );
    #[cfg(windows)]
    if s.preview && screenshot::popup(name) {
        open();
    }
    view()
        .flex_col()
        .child(row(name, trigger))
        .child(dynamic(move || {
            let Some(pos) = place.get() else {
                return view().h(px(0.)).into_element();
            };
            let phase = animated_value(if s.preview || reduce_motion() { 1. } else { 0. });
            effect(move || {
                if opened.get() {
                    let _ = phase.timing(1., duration(150.), Easing::Bezier(0.22, 1., 0.36, 1.));
                } else {
                    let _ = phase.timing(0., duration(115.), Easing::Bezier(0.4, 0., 1., 1.));
                }
            });
            let search = searchable.get();
            let list = view().flex_col().p(px(4.)).child(dynamic(move || {
                let ids = visible.get();
                let items = entries.get();
                let current = selected.get();
                view()
                    .flex_col()
                    .when(ids.is_empty(), |v| {
                        v.child(view().px(px(12.)).py(px(8.)).child(line(
                            "无匹配结果",
                            13.,
                            t.muted,
                        )))
                    })
                    .children(ids.into_iter().map(|i| {
                        let active = items[i] == current;
                        let title = label(&items[i]);
                        let option = element_ref();
                        action(title, move || commit(i))
                            .role(AccessibilityRole::Option)
                            .accessibility_state(AccessibilityState {
                                selected: active,
                                ..Default::default()
                            })
                            .element_ref(&option)
                            .when(active, |v| {
                                v.on_layout(move |_: &Bounds<Points>| {
                                    option.reveal(
                                        nsh_core::RevealOptions::default()
                                            .vertical(nsh_core::ScrollAlignment::Nearest)
                                            .animated(false),
                                    )
                                })
                            })
                            .h(px(32.))
                            .rounded(px(4.))
                            .gap(px(12.))
                            .justify_start()
                            .when(active, |v| v.bg(rgb(BLUE)).hover(|v| v.bg(rgb(BLUE))))
                            .when(!active, |v| v.hover(move |v| v.bg(rgb(t.soft))))
                            .child(
                                line(title, 13., if active { 0xffffff } else { t.muted })
                                    .min_w(px(0.))
                                    .truncate()
                                    .flex_1(),
                            )
                            .when(active, |v| {
                                v.child(view().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(0xffffff)))
                            })
                    }))
            }));
            let panel = view()
                .flex_col()
                .when(pos.up, |v| v.flex_col_reverse())
                .role(AccessibilityRole::Listbox)
                .label(name)
                .w_full()
                .h_full()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(rgb(if dark() { 0x1f1f1f } else { t.surface }))
                .shadow(menu_shadow())
                .transform_origin(TransformOrigin {
                    y: relative(if pos.up { 1. } else { 0. }).into(),
                    ..Default::default()
                })
                .bind_opacity(&phase)
                .bind_translate_y(&phase.mul(4.).add(-4.))
                .bind_scale(&phase.mul(0.02).add(0.98))
                .when(search, |v| {
                    v.child(
                        view()
                            .flex_none()
                            .p(px(4.))
                            .border_color(rgb(t.line))
                            .when(pos.up, |v| v.border_t_1())
                            .when(!pos.up, |v| v.border_b_1())
                            .child(
                                input()
                                    .label("搜索麦克风")
                                    .placeholder("搜索麦克风…")
                                    .auto_focus(!s.preview)
                                    .value(move || query.get())
                                    .on_change(move |v: &str| query.set(v.into()))
                                    .on_key_down(down)
                                    .on_submit(move |_: &str| {
                                        let ids = visible.get_untracked();
                                        if let Some(&first) = ids.first() {
                                            let current = selected.get_untracked();
                                            let id = entries.with_untracked(|items| {
                                                ids.iter()
                                                    .find(|&&i| items[i] == current)
                                                    .copied()
                                                    .unwrap_or(first)
                                            });
                                            commit(id);
                                        }
                                    })
                                    .font_family(FONT)
                                    .text_size(px(13.))
                                    .text_color(rgb(t.fg))
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(4.))
                                    .bg(rgb(t.surface))
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .focus(move |v| v.border_color(rgb(t.accent))),
                            ),
                    )
                })
                .child(scroll().flex_1().min_h(px(0.)).child(list));
            overlay()
                .anchor(&anchor)
                .align(Align::End)
                .placement(if pos.up {
                    Placement::Top
                } else {
                    Placement::Bottom
                })
                .offset(px(6.))
                .margin(px(8.))
                .w(px(pos.width))
                .h(move || {
                    Length::from(px((visible.get().len().max(1) as f32 * 32.
                        + 10.
                        + if search { 39. } else { 0. })
                    .min(pos.limit)))
                })
                .closing(move || !opened.get())
                .pointer_events(move || {
                    if opened.get() {
                        PointerEvents::Auto
                    } else {
                        PointerEvents::None
                    }
                })
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus()
                })
                .child(panel)
                .into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_menu_prefers_below_until_search_and_results_no_longer_fit() {
        assert_eq!(position(300., 330., 500., true), (false, 156.));
        assert_eq!(position(300., 330., 480., true), (true, 286.));
        assert_eq!(position(300., 330., 480., false), (false, 136.));
    }
    #[test]
    fn filtered_options_keep_their_original_indices() {
        let items = vec![String::new(), "USB Mic".into(), "Virtual".into()];
        assert_eq!(matches(&items, " usb "), vec![1]);
        assert_eq!(matches(&items, "系统"), vec![0]);
    }
}
