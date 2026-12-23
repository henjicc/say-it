use crate::{
    application::Page,
    picker::{Picker, dropdown},
    polish::{Catalog, LIMIT, local},
    smart_prompt::*,
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

pub const DIALOG: (Page, usize) = (Page::Dictation, usize::MAX - 1);
const TOKENS: [(&str, &str, u32, u32); 5] = [
    ("识别文本", TEXT_PLACEHOLDER, 0x2563eb, 0x60a5fa),
    (
        "软件上下文",
        ACTIVE_APP_CONTEXT_PLACEHOLDER,
        0x059669,
        0x34d399,
    ),
    ("全局上下文", GLOBAL_CONTEXT_PLACEHOLDER, 0x7c3aed, 0xa78bfa),
    ("全局热词", HOTWORDS_PLACEHOLDER, 0xd97706, 0xfbbf24),
    ("使用场景", APP_SCENE_PLACEHOLDER, 0x0891b2, 0x22d3ee),
];
const DELETE: &str = "M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7";
const LOCAL_NOTICE: &str = "当前使用的是本地整理模型，仅支持「场景感知润色」和「通用润色」模板。";
const MISSING: &str = "缺少必选占位符 {{text}}";

pub fn controls(s: Studio) -> View {
    let t = theme();
    view().child(row("润色模板",view().flex_row().items_center().max_w(relative(0.76)).gap(px(8.))
        .child(dropdown(s,Picker::PolishTemplate).max_w(px(160.)).min_w(px(0.)))
        .child(secondary("管理模板",move||s.modal.set(Some(DIALOG))).disabled(move||s.mode_locked()))))
        .child(dynamic(move||s.prefs.with(|p|{
            let item=p.polish_templates.current();
            if p.dictation_service().is_none() {
                if !local(item){return view().child(line(LOCAL_NOTICE,12.,t.muted))}
            }else if !item.prompt.contains(TEXT_PLACEHOLDER){
                return view().child(line(MISSING,12.,t.muted))
            }
            view()
        })))
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    Delete(usize),
    Purge(usize),
    Reset(usize),
}

#[derive(Clone, Copy)]
struct Manager {
    s: Studio,
    selected: Signal<usize>,
    trash: Signal<bool>,
    pending: Signal<Option<Confirm>>,
    title: ElementRef,
    prompt: ElementRef,
    list: ElementRef,
    rows: Stored<std::rc::Rc<Vec<ElementRef>>>,
    dragging: Signal<Option<(usize, usize)>>,
}
impl Manager {
    fn read<T>(self, f: impl FnOnce(&Catalog) -> T) -> T {
        self.s.prefs.with(|p| f(&p.polish_templates))
    }
    fn edit(self, f: impl FnOnce(&mut Catalog)) {
        self.s.prefs.update(|p| f(&mut p.polish_templates))
    }
    fn select(self, i: usize) {
        self.selected.set(i);
        self.trash.set(false);
        self.prompt.set_selection(0, 0);
    }
    fn reorder(self, i: usize, target: usize) {
        if i != target {
            reveal();
            self.edit(|c| {
                self.selected
                    .set(c.reorder(i, target, self.selected.get_untracked()))
            })
        }
    }
    fn add(self, copy: Option<usize>) {
        self.edit(|c| {
            if c.items.len() < LIMIT {
                self.select(c.add(copy))
            }
        });
        self.title.focus();
        self.title.select_all();
        if copy.is_none() {
            self.list.scroll_to(
                point(px(0.), px(self.selected.get_untracked() as f32 * 46.)),
                !reduce_motion(),
            )
        }
    }
    fn toolbar(self) -> View {
        let t = theme();
        let counts = computed(move || self.read(|c| (c.items.len(), c.trash.len())));
        view()
            .flex_row()
            .flex_wrap()
            .gap(px(6.))
            .items_center()
            .px(px(20.))
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(t.line))
            .child(dynamic(move || {
                let (n, deleted) = counts.get();
                let label = if deleted == 0 {
                    "回收站".into()
                } else {
                    format!("回收站 ({deleted})")
                };
                segments(
                    &[&format!("模板 ({n})"), &label],
                    move || self.trash.get() as usize,
                    move |i| self.trash.set(i == 1),
                )
                .w(px(if deleted == 0 { 148. } else { 176. }))
            }))
            .child(view().flex_1())
            .child(when(
                move || self.read(|c| !c.missing().is_empty()),
                move || {
                    button("补回内置", false, move || {
                        self.edit(|c| c.items.extend(c.missing()))
                    })
                },
            ))
            .child(primary_face(
                action("新建模板", move || self.add(None))
                    .h(px(28.))
                    .disabled(move || counts.get().0 >= LIMIT)
                    .child(glyph("M5 12h14M12 5v14", on_accent(), 14.))
                    .child(line("新建模板", 12., on_accent())),
            ))
    }
    fn list_item(self, i: usize, label: String, active: bool) -> View {
        let t = theme();
        let selected = move || self.selected.get() == i;
        let color = move || if selected() { on_accent() } else { t.fg };
        let to = move |e: &ResponderEvent| {
            let len = self
                .s
                .prefs
                .with_untracked(|p| p.polish_templates.items.len());
            (i as isize + (e.gesture.delta.y.0 / 46.).round() as isize).clamp(0, len as isize - 1)
                as usize
        };
        let moving = move || self.dragging.get().is_some_and(|(from, _)| from == i);
        action(&label, move || self.select(i))
            .element_ref(&self.rows.get()[i])
            .tooltip(line("拖动左侧手柄或按 Alt + ↑ / ↓ 调整顺序", 12., t.fg))
            .on_key_down(move |e: &KeyEvent| {
                if !e.modifiers.alt {
                    return;
                }
                let target = match e.key.as_ref() {
                    "ArrowUp" if i > 0 => i - 1,
                    "ArrowDown"
                        if i + 1
                            < self
                                .s
                                .prefs
                                .with_untracked(|p| p.polish_templates.items.len()) =>
                    {
                        i + 1
                    }
                    _ => return,
                };
                self.reorder(i, target);
                self.rows.get()[target].focus();
            })
            .h(px(42.))
            .rounded(px(8.))
            .flex_row()
            .justify_start()
            .gap(px(8.))
            .border_1()
            .border_color(move || -> AdaptiveColor {
                if self
                    .dragging
                    .get()
                    .is_some_and(|(from, to)| from != i && to == i)
                {
                    rgb(t.accent).into()
                } else {
                    rgba(0).into()
                }
            })
            .bg(move || -> AdaptiveColor {
                if selected() {
                    rgb(t.accent).into()
                } else {
                    rgba(0).into()
                }
            })
            .hover(move |v| v.bg(move || rgb(if selected() { t.accent } else { t.hover })))
            .opacity(move || if moving() { 0.54_f32 } else { 1. })
            .child(
                view()
                    .w(px(16.))
                    .h(px(34.))
                    .justify_center()
                    .pointer_events(PointerEvents::BoxOnly)
                    .claim_touches(TouchClaim::on_move())
                    .on_responder_grant(move |_: &ResponderEvent| self.dragging.set(Some((i, i))))
                    .on_responder_move(move |e: &ResponderEvent| {
                        self.dragging.set(Some((i, to(e))))
                    })
                    .on_responder_terminate(move |_: &ResponderEvent| self.dragging.set(None))
                    .on_responder_release(move |e: &ResponderEvent| {
                        self.dragging.set(None);
                        self.reorder(i, to(e));
                    })
                    .child(dynamic(move || {
                        glyph(
                            "M9 5h.1M9 12h.1M9 19h.1M15 5h.1M15 12h.1M15 19h.1",
                            color(),
                            14.,
                        )
                    })),
            )
            .child(
                line(label, 13., t.fg)
                    .text_color(move || rgb(color()))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate(),
            )
            .when(active, |v| {
                v.child(
                    view()
                        .rounded(px(5.))
                        .px(px(6.))
                        .py(px(3.))
                        .bg(move || -> AdaptiveColor {
                            if selected() {
                                rgba(0xffffff30).into()
                            } else {
                                rgb(t.soft).into()
                            }
                        })
                        .child(line("当前", 11., t.accent).text_color(move || {
                            rgb(if selected() { on_accent() } else { t.accent })
                        })),
                )
            })
    }
    fn sidebar(self) -> View {
        let t = theme();
        let entries = computed(move || {
            self.read(|c| {
                c.items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (item.label(), i == c.active))
                    .collect::<Vec<_>>()
            })
        });
        view()
            .w(px(240.))
            .max_w(relative(0.255))
            .border_r_1()
            .border_color(rgb(t.line))
            .child(
                scroll()
                    .flex_1()
                    .min_h(px(0.))
                    .element_ref(&self.list)
                    .child(dynamic(move || {
                        view().p(px(8.)).gap(px(4.)).children(
                            entries
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(i, (name, current))| self.list_item(i, name, current)),
                        )
                    })),
            )
    }

    fn form(self) -> View {
        let t = theme();
        let selected = move || self.selected.get();
        let current = move || self.selected.get_untracked();
        let dirty = move || {
            self.read(|c| {
                c.original(selected())
                    .is_some_and(|item| item != &c.items[selected()])
            })
        };
        let name = editor(
            "模板名称",
            "输入模板名称",
            32.,
            move || self.read(|c| c.items[selected()].name.clone()),
            move |v| self.edit(|c| c.items[current()].name = v.into()),
        )
        .element_ref(&self.title)
        .flex_1()
        .min_w(px(90.))
        .text_size(px(13.));
        let prompt = editor(
            "提示词",
            "",
            180.,
            move || self.read(|c| c.items[selected()].prompt.clone()),
            move |v| self.edit(|c| c.items[current()].prompt = v.into()),
        )
        .element_ref(&self.prompt)
        .scrollbar(nsh_core::ScrollbarSetting::Hidden)
        .flex_1()
        .min_h(px(0.))
        .py(px(8.))
        .text_size(px(13.))
        .line_height(nsh_core::LineHeight::Multiple(1.60));
        let action_icon = move |label: &'static str, path: &'static str, f: fn(Self, usize)| {
            action(label, move || f(self, current()))
                .h(px(28.))
                .px(px(8.))
                .child(glyph(path, t.muted, 14.))
                .child(line(label, 12., t.muted))
        };
        view()
            .flex_1()
            .min_w(px(0.))
            .p(px(16.))
            .gap(px(10.))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .child(name)
                    .child(when(
                        move || self.read(|c| c.active != selected()),
                        move || {
                            secondary("设为当前", move || self.edit(|c| c.active = current()))
                        },
                    ))
                    .child(
                        action_icon("复制", COPY, |m, i| m.add(Some(i)))
                            .disabled(move || self.read(|c| c.items.len() >= LIMIT)),
                    )
                    .child(when(dirty, move || {
                        action_icon("恢复默认", UNDO, |m, i| {
                            m.edit(|c| {
                                if let Some(original) = c.original(i) {
                                    c.items[i] = original.clone();
                                }
                            });
                            m.s.message.set("已恢复默认模板内容".into());
                        })
                    }))
                    .child(
                        action_icon("删除", DELETE, |m, i| {
                            m.pending.set(Some(Confirm::Delete(i)))
                        })
                        .disabled(move || self.read(|c| c.items.len() == 1)),
                    ),
            )
            .child(when(
                move || {
                    self.s.prefs.with(|p| {
                        p.dictation_service().is_none()
                            && !local(&p.polish_templates.items[selected()])
                    })
                },
                move || view().child(line(LOCAL_NOTICE, 12., t.muted)),
            ))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(TOKENS.map(|(label, token, light, night)| {
                        action(label, move || {
                            self.prompt.focus();
                            self.prompt.insert_text(token);
                        })
                        .h(px(28.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(rgb(t.surface))
                        .tooltip(line(
                            if token == ACTIVE_APP_CONTEXT_PLACEHOLDER {
                                "插入软件上下文。未开启时留空。".into()
                            } else {
                                format!("插入 {token}")
                            },
                            12.,
                            t.fg,
                        ))
                        .child(
                            view()
                                .w(px(8.))
                                .h(px(8.))
                                .rounded(px(4.))
                                .bg(rgb(if dark() { night } else { light })),
                        )
                        .child(line(label, 12., t.fg))
                    })),
            )
            .child(prompt)
            .child(dynamic(move || {
                let text_val = self.read(|c| c.items[selected()].prompt.clone());
                let used: Vec<_> = TOKENS
                    .into_iter()
                    .filter(|&(_, tok, _, _)| text_val.contains(tok))
                    .collect();
                if used.is_empty() {
                    return view();
                }
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(line("已引用变量：", 11.5, t.subtle))
                    .children(used.into_iter().map(move |(label, tok, light, night)| {
                        let c = if dark() { night } else { light };
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(blend(t.bg, c, 32)))
                            .bg(rgb(blend(t.bg, c, 12)))
                            .px(px(6.))
                            .py(px(1.))
                            .child(
                                text(tok)
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(rgb(c)),
                            )
                            .child(line(label, 11., t.muted))
                    }))
            }))
            .child(when(
                move || self.read(|c| !c.items[selected()].prompt.contains(TEXT_PLACEHOLDER)),
                move || view().child(line(MISSING, 12., t.warn)),
            ))
    }

    fn deleted(self) -> View {
        let t = theme();
        let items = self.read(|c| c.trash.clone());
        let picked = signal(0usize);
        view()
            .flex_1()
            .min_h(px(0.))
            .when(items.is_empty(), |v| {
                v.items_center()
                    .justify_center()
                    .child(line("回收站为空", 13., t.muted))
            })
            .when(!items.is_empty(), |v| {
                let total = items.len();
                let list_items = items.clone();
                let detail_items = items;
                let left = scroll()
                    .w(px(210.))
                    .flex_none()
                    .border_r_1()
                    .border_color(rgb(t.line))
                    .child(view().p(px(8.)).gap(px(4.)).children(
                        list_items.into_iter().enumerate().map(move |(i, entry)| {
                            let time = chrono::DateTime::from_timestamp_millis(entry.time)
                                .map(|v| {
                                    v.with_timezone(&chrono::Local)
                                        .format("%m/%d %H:%M")
                                        .to_string()
                                })
                                .unwrap_or_else(|| "未知时间".into());
                            let is_sel = move || picked.get().min(total.saturating_sub(1)) == i;
                            action(&entry.template.label(), move || picked.set(i))
                                .w_full()
                                .h(Length::Auto)
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(6.))
                                .flex_col()
                                .items_start()
                                .gap(px(2.))
                                .bg(move || -> AdaptiveColor {
                                    rgb(if is_sel() { t.soft } else { t.bg }).into()
                                })
                                .child(
                                    line(entry.template.label(), 13., t.fg)
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate(),
                                )
                                .child(line(format!("删除于 {time}"), 11., t.subtle))
                        }),
                    ));
                let right = view().flex_1().min_w(px(0.)).min_h(px(0.)).child(dynamic(move || {
                    let i = picked.get().min(detail_items.len().saturating_sub(1));
                    let Some(entry) = detail_items.get(i) else {
                        return view();
                    };
                    let time = chrono::DateTime::from_timestamp_millis(entry.time)
                        .map(|v| {
                            v.with_timezone(&chrono::Local)
                                .format("%Y/%m/%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_else(|| "未知时间".into());
                    let prompt_text = entry.template.prompt.clone();
                    let used: Vec<_> = TOKENS
                        .into_iter()
                        .filter(|&(_, tok, _, _)| prompt_text.contains(tok))
                        .collect();
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .p(px(16.))
                        .gap(px(10.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap(px(2.))
                                        .child(
                                            line(entry.template.label(), 14., t.fg)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .truncate(),
                                        )
                                        .child(line(format!("删除于 {time}"), 11.5, t.subtle)),
                                )
                                .child(
                                    secondary("恢复", move || {
                                        self.edit(|c| self.select(c.restore(i)));
                                        self.trash.set(false);
                                    })
                                    .disabled(move || self.read(|c| c.items.len() >= LIMIT)),
                                )
                                .child(danger_text_button("彻底删除", move || {
                                    self.pending.set(Some(Confirm::Purge(i)))
                                })),
                        )
                        .when(!used.is_empty(), |v| {
                            v.child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(used.into_iter().map(move |(label, tok, light, night)| {
                                        let c = if dark() { night } else { light };
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgb(blend(t.bg, c, 32)))
                                            .bg(rgb(blend(t.bg, c, 12)))
                                            .px(px(6.))
                                            .py(px(1.))
                                            .child(
                                                text(tok)
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.))
                                                    .text_color(rgb(c)),
                                            )
                                            .child(line(label, 11., t.muted))
                                    })),
                            )
                        })
                        .child(
                            scroll()
                                .flex_1()
                                .min_h(px(0.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.line))
                                .bg(rgb(t.surface))
                                .child(
                                    view()
                                        .p(px(12.))
                                        .child(raw_line(prompt_text, 13., t.fg)),
                                ),
                        )
                }));
                v.flex_row().child(left).child(right)
            })
    }

    fn confirm(self, pending: Confirm) -> AnyElement {
        let t = theme();
        let (title, description, button_label) = self.read(|c| match pending {
            Confirm::Delete(i) => {
                let mut body =
                    format!("确认删除“{}”吗？移入回收站后仍可找回。", c.items[i].label());
                if let Some(entry) = c.trash.get(LIMIT - 1) {
                    body.push_str(&format!(
                        "回收站已满，将永久清除“{}”。",
                        entry.template.label()
                    ))
                }
                ("删除模板", body, "删除")
            }
            Confirm::Purge(i) => (
                "彻底删除模板",
                format!(
                    "确认彻底删除“{}”吗？此操作无法撤销。",
                    c.trash[i].template.label()
                ),
                "彻底删除",
            ),
            Confirm::Reset(i) => (
                "恢复默认",
                format!(
                    "确认恢复“{}”的默认内容吗？当前修改将丢失。",
                    c.items[i].label()
                ),
                "恢复默认",
            ),
        });
        let close = move || self.pending.set(None);
        overlay()
            .on_cancel(close)
            .absolute()
            .inset(px(0.))
            .items_center()
            .justify_center()
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(0x00000048))
                    .on_press(close),
            )
            .child(
                view()
                    .w(px(400.))
                    .max_w(relative(0.9))
                    .rounded(px(10.))
                    .p(px(18.))
                    .gap(px(15.))
                    .bg(rgb(t.overlay))
                    .shadow(menu_shadow())
                    .child(line(title, 15., t.fg).font_weight(FontWeight::SEMIBOLD))
                    .child(line(description, 13., t.fg))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.))
                            .child(secondary("取消", close))
                            .child(button(button_label, true, move || {
                                close();
                                let mut removed_id: Option<String> = None;
                                self.edit(|c| match pending {
                                    Confirm::Delete(i) => {
                                        removed_id = c.items.get(i).map(|t| t.id.clone());
                                        self.select(c.remove(i));
                                    }
                                    Confirm::Purge(i) => {
                                        removed_id =
                                            c.trash.get(i).map(|t| t.template.id.clone());
                                        c.trash.remove(i);
                                    }
                                    Confirm::Reset(i) => {
                                        if let Some(original) = c.original(i) {
                                            c.items[i] = original.clone()
                                        }
                                    }
                                });
                                if let Some(tid) = removed_id {
                                    self.s.prefs.update(|p| {
                                        for prof in &mut p.profiles {
                                            if prof.smart_template_id.as_deref() == Some(tid.as_str())
                                            {
                                                prof.smart_template_id = None;
                                            }
                                        }
                                    });
                                }
                            })),
                    ),
            )
            .into_element()
    }
}
pub fn dialog(s: Studio) -> View {
    let manager = Manager {
        s,
        selected: signal(s.prefs.with_untracked(|p| p.polish_templates.active)),
        trash: signal(s.preview && std::env::args().nth(11).as_deref() == Some("polishtrash")),
        pending: signal(None),
        title: element_ref(),
        prompt: element_ref(),
        list: element_ref(),
        rows: stored(std::rc::Rc::new(
            (0..LIMIT.max(s.prefs.with_untracked(|p| p.polish_templates.items.len())))
                .map(|_| element_ref())
                .collect(),
        )),
        dragging: signal(None),
    };
    view()
        .flex_1()
        .min_h(px(0.))
        .relative()
        .child(manager.toolbar())
        .child(dynamic(move || {
            if manager.trash.get() {
                manager.deleted()
            } else {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_row()
                    .child(manager.sidebar())
                    .child(manager.form())
            }
        }))
        .child(dynamic(move || {
            let t = theme();
            let (total, trash_n, active_name) = manager.read(|c| {
                (
                    c.items.len(),
                    c.trash.len(),
                    c.items
                        .get(c.active)
                        .map(|v| v.label().to_owned())
                        .unwrap_or_default(),
                )
            });
            view()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_between()
                .px(px(16.))
                .h(px(36.))
                .border_t_1()
                .border_color(rgb(t.line))
                .bg(rgb(t.surface))
                .child(line(
                    format!("共 {total} / {LIMIT} 个模板 · 回收站 {trash_n} 项"),
                    11.5,
                    t.subtle,
                ))
                .child(line(format!("当前生效：{active_name}"), 11.5, t.muted))
        }))
        .child(dynamic(move || match manager.pending.get() {
            Some(pending) => manager.confirm(pending),
            None => view().h(px(0.)).into_element(),
        }))
}
