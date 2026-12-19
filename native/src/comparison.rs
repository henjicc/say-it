use crate::{
    application::{Comparison, Page, Recognition, SpeechModel},
    engine::{Compared, Source},
    panels::dropzone,
    picker::{Picker, dropdown},
    state::{Activity, Studio},
    widgets::*,
};
use nsh_core::prelude::*;
use std::path::PathBuf;

#[derive(Clone, Default, PartialEq)]
struct Cell {
    text: String,
    partial: String,
    error: Option<String>,
    done: bool,
    cancelled: bool,
}
#[derive(Clone, Copy)]
pub struct Results {
    pub file: Signal<Option<PathBuf>>,
    pub duration: Signal<u64>,
    cells: [Signal<Cell>; SpeechModel::ALL.len()],
}
impl Results {
    pub fn new() -> Self {
        Self {
            file: signal(None),
            duration: signal(0),
            cells: std::array::from_fn(|_| signal(Cell::default())),
        }
    }
    pub fn receive(self, model: SpeechModel, event: Compared) {
        self.cells[model as usize].update(|cell| match event {
            Compared::Text { finals, partial } => {
                if !finals.is_empty() {
                    if !cell.text.is_empty() {
                        cell.text.push('\n')
                    }
                    cell.text.push_str(&finals)
                }
                cell.partial = partial;
            }
            Compared::Error(e) => cell.error = Some(e),
            Compared::Done => {
                cell.done = true;
                cell.partial.clear()
            }
        })
    }
    pub fn fail_if_running(self, model: SpeechModel, error: &str, cancelled: bool) {
        self.cells[model as usize].update(|c| {
            if !c.done && c.error.is_none() {
                if cancelled {
                    c.cancelled = true
                } else {
                    c.error = Some(error.into())
                }
            }
        })
    }
    pub fn clear(self) {
        self.duration.set(0);
        for c in self.cells {
            c.set(Cell::default())
        }
    }
}
fn running(s: Studio) -> bool {
    s.busy.get().is_some_and(|v| v.0 == Page::Models)
}
fn toggle(s: Studio) {
    if running(s) {
        s.stop();
        return;
    }
    let setup = s.prefs.with_untracked(|p| p.comparison.clone());
    if setup.models().next().is_none() {
        s.message.set("请至少选择一个模型".into());
        return;
    }
    let source = if setup.upload {
        let Some(path) = s.comparison.file.get_untracked() else {
            s.message.set("请先选择音频文件".into());
            return;
        };
        Source::File(path, Recognition::File)
    } else {
        Source::Live
    };
    s.comparison.clear();
    s.start(Page::Models, source)
}
fn result(s: Studio, model: SpeechModel) -> View {
    let t = theme();
    let cell = s.comparison.cells[model as usize];
    let body = move || {
        cell.with(|c| {
            if let Some(e) = &c.error {
                return format!("{e}\n{}{}", c.text, c.partial);
            }
            if c.text.is_empty() && c.partial.is_empty() {
                return "—".into();
            }
            format!("{}{}", c.text, c.partial)
        })
    };
    let status = computed(move || {
        cell.with(|c| {
            if c.cancelled {
                ("已取消", t.muted)
            } else if c.error.is_some() {
                ("出错", RED)
            } else if c.done {
                ("已完成", t.success)
            } else if running(s) {
                ("识别中…", REC)
            } else {
                ("等待中", t.faint)
            }
        })
    });
    let scroller = element_ref();

    entrance(
        view()
            .h(px(192.))
            .relative()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.surface))
            .rounded(px(8.))
            .child(
                scroll().element_ref(&scroller).flex_1().child(
                    view()
                        .on_layout(move |_: &Bounds<Points>| {
                            if running(s) {
                                scroller.scroll_to_end(false)
                            }
                        })
                        .p(px(12.))
                        .pb(px(32.))
                        .child(text(body).font_family(FONT).text_size(px(14.)).text_color(
                            move || {
                                rgb(if cell.with(|c| c.error.is_some()) {
                                    RED
                                } else {
                                    t.muted
                                })
                            },
                        )),
                ),
            )
            .child(
                view()
                    .absolute()
                    .bottom(px(8.))
                    .right(px(8.))
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.well))
                    .rounded_full()
                    .px(px(8.))
                    .py(px(2.))
                    .child(
                        view()
                            .rounded_full()
                            .w(px(6.))
                            .h(px(6.))
                            .bg(move || rgb(status.get().1)),
                    )
                    .child(
                        text(move || crate::i18n::t(status.get().0).into_owned())
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.subtle)),
                    ),
            ),
        0.,
    )
}
fn slot(s: Studio, i: usize) -> View {
    let selected = computed(move || {
        s.prefs
            .with(|p| p.comparison.slots.get(i).copied().flatten())
    });
    view()
        .min_w(px(0.))
        .flex_1()
        .gap(px(8.))
        .child(dropdown(s, Picker::Compare(i)))
        .child(dynamic(move || {
            view().when_some(selected.get(), |v, m| v.child(result(s, m)))
        }))
}

pub fn panel(s: Studio) -> View {
    let t = theme();
    let upload = computed(move || s.prefs.with(|p| p.comparison.upload));
    let rows = computed(move || s.prefs.with(|p| p.comparison.slots.len() / 2));
    let cloud = move || {
        s.prefs
            .with(|p| p.execution == crate::application::ExecutionMode::Cloud)
    };
    let disabled = move || s.busy.get().is_some() || cloud();
    let change = move |add: bool| {
        reveal();
        s.prefs.update(|p| {
            let slots = &mut p.comparison.slots;
            if add && slots.len() < Comparison::LIMIT {
                slots.extend([None, None])
            } else if !add && slots.len() > 2 {
                slots.truncate(slots.len() - 2)
            }
        });
    };
    cleanup(move || {
        if s.busy
            .try_get()
            .flatten()
            .is_some_and(|v| v.0 == Page::Models)
        {
            s.stop()
        }
    });
    view()
        .gap(px(24.))
        .child(
            view()
                .gap(px(12.))
                .child(
                    view().items_start().child(
                        view()
                            .flex_row()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .p(px(4.))
                            .gap(px(4.))
                            .bg(rgb(t.surface))
                            .children(["录音", "上传音频文件"].into_iter().enumerate().map(
                                move |(i, name)| {
                                    dynamic(move || {
                                        button(name, upload.get() == (i == 1), move || {
                                            if upload.get_untracked() != (i == 1) {
                                                reveal();
                                                s.comparison.clear();
                                                s.prefs.update(|p| p.comparison.upload = i == 1)
                                            }
                                        })
                                        .h(px(28.))
                                        .disabled(disabled)
                                    })
                                },
                            )),
                    ),
                )
                .child(when(
                    move || upload.get(),
                    move || dropzone(s, Page::Models, false).disabled(disabled),
                )),
        )
        .child(
            view()
                .gap(px(12.))
                .child(dynamic(move || {
                    view().gap(px(12.)).children((0..rows.get()).map(move |r| {
                        view()
                            .flex_row()
                            .gap(px(12.))
                            .child(slot(s, r * 2))
                            .child(slot(s, r * 2 + 1))
                    }))
                }))
                .child(when(
                    move || !running(s),
                    move || {
                        view()
                            .flex_row()
                            .gap(px(8.))
                            .child(secondary("+ 增加一行", move || change(true)).disabled(
                                move || disabled() || rows.get() * 2 >= Comparison::LIMIT,
                            ))
                            .child(
                                secondary("- 删除一行", move || change(false))
                                    .disabled(move || disabled() || rows.get() <= 1),
                            )
                    },
                )),
        )
        .child(
            view()
                .child(when(
                    move || running(s),
                    move || {
                        view()
                            .gap(px(8.))
                            .mb(px(12.))
                            .child(when(
                                move || upload.get() && s.comparison.duration.get() > 0,
                                move || {
                                    view()
                                        .h(px(6.))
                                        .w_full()
                                        .rounded_full()
                                        .bg(rgb(t.well))
                                        .child(
                                            view()
                                                .h_full()
                                                .bg(rgb(t.accent))
                                                .rounded_full()
                                                .transition()
                                                .duration(duration(180.))
                                                .w(move || {
                                                    Length::from(relative(
                                                        (s.elapsed.get() as f32
                                                            / s.comparison.duration.get().max(1)
                                                                as f32)
                                                            .min(1.),
                                                    ))
                                                }),
                                        )
                                },
                            ))
                            .child(
                                text(move || {
                                    format!(
                                        "{}  {}",
                                        crate::i18n::t(&s.status.get()),
                                        crate::application::short_clock(s.elapsed.get())
                                    )
                                })
                                .font_family(FONT)
                                .text_size(px(13.))
                                .text_color(rgb(t.muted)),
                            )
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .child(dynamic(move || {
                            let label = match s.busy.get() {
                                Some((Page::Models, Activity::Mic)) => "停止录音",
                                Some((Page::Models, _)) => "停止对比",
                                _ => "开始对比",
                            };
                            button(label, true, move || toggle(s))
                                .disabled(move || disabled() && !running(s))
                        }))
                        .child(dynamic(move || {
                            line(
                                if cloud() {
                                    "纯云端模式已暂停本地模型对比。"
                                } else {
                                    "使用本地模型，音频不会上传。"
                                },
                                12.,
                                t.subtle,
                            )
                        })),
                ),
        )
}
