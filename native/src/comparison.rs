use crate::{
    application::{Comparison, Page, Recognition},
    engine::{CompareStatus, Compared, Source},
    panels::dropzone,
    picker::{Picker, dropdown},
    state::{Activity, Studio},
    widgets::*,
};
use nsh_core::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Default, PartialEq)]
struct Cell {
    text: String,
    partial: String,
    error: Option<String>,
    status: Option<CompareStatus>,
    done: bool,
    cancelled: bool,
}
#[derive(Clone, Copy)]
pub struct Results {
    pub file: Signal<Option<PathBuf>>,
    pub duration: Signal<u64>,
    pub global_error: Signal<String>,
    cells: Signal<HashMap<String, Cell>>,
}
impl Results {
    pub fn new() -> Self {
        Self {
            file: signal(None),
            duration: signal(0),
            global_error: signal(String::new()),
            cells: signal(HashMap::new()),
        }
    }
    pub fn receive(self, model: String, event: Compared) {
        self.cells.update(|map| {
            let cell = map.entry(model).or_default();
            match event {
                Compared::Status(st) => {
                    cell.status = Some(st);
                }
                Compared::Text { finals, partial } => {
                    if !finals.is_empty() {
                        if !cell.text.is_empty() {
                            cell.text.push('\n')
                        }
                        cell.text.push_str(&finals)
                    }
                    cell.partial = partial;
                }
                Compared::Error(e) => {
                    cell.error = Some(e);
                    cell.status = Some(CompareStatus::Error);
                }
                Compared::Done => {
                    cell.done = true;
                    cell.status = Some(CompareStatus::Done);
                    cell.partial.clear()
                }
            }
        })
    }
    pub fn fail_if_running(self, model: &str, error: &str, cancelled: bool) {
        self.cells.update(|map| {
            let c = map.entry(model.to_owned()).or_default();
            if !c.done && c.error.is_none() {
                if cancelled {
                    c.cancelled = true;
                } else {
                    c.error = Some(error.into());
                    c.status = Some(CompareStatus::Error);
                }
            }
        })
    }
    pub fn clear(self) {
        self.duration.set(0);
        self.global_error.set(String::new());
        self.cells.set(HashMap::new());
    }
}
fn running(s: Studio) -> bool {
    s.busy.get().is_some_and(|v| v.0 == Page::Models)
}
fn toggle(s: Studio) {
    if running(s) {
        if matches!(s.busy.get_untracked(), Some((Page::Models, Activity::Mic))) {
            s.stop();
        } else {
            s.cancel_active();
        }
        return;
    }
    s.comparison.global_error.set(String::new());
    let setup = s.prefs.with_untracked(|p| p.comparison.clone());
    if setup.models().is_empty() {
        s.comparison.global_error.set("请至少选择一个模型".into());
        return;
    }
    let source = if setup.upload {
        let Some(path) = s.comparison.file.get_untracked() else {
            s.comparison.global_error.set("请先选择音频文件".into());
            return;
        };
        Source::File(path, Recognition::File)
    } else {
        Source::Live
    };
    s.comparison.clear();
    s.start(Page::Models, source)
}
fn format_cell_body(text: &str, partial: &str) -> String {
    if text.is_empty() && partial.is_empty() {
        return "—".into();
    }
    if text.is_empty() {
        return partial.to_owned();
    }
    if partial.is_empty() {
        return text.to_owned();
    }
    format!("{text}\n{partial}")
}

fn result(s: Studio, model_key: String) -> View {
    let t = theme();
    let key = stored(model_key);
    let cell_of = move || {
        s.comparison
            .cells
            .with(|m| m.get(&key.get()).cloned().unwrap_or_default())
    };
    let body = move || {
        let c = cell_of();
        format_cell_body(&c.text, &c.partial)
    };
    let error_msg = move || cell_of().error.unwrap_or_default();
    let status = computed(move || {
        let c = cell_of();
        if c.cancelled {
            return ("已取消", t.muted);
        }
        if c.error.is_some() {
            return ("出错", t.err);
        }
        if c.done {
            return ("已完成", t.success);
        }
        match c.status {
            Some(CompareStatus::Queued) => ("排队中", t.faint),
            Some(CompareStatus::Connecting) => ("连接中…", t.warn),
            Some(CompareStatus::Streaming) => ("流式识别中", REC),
            Some(CompareStatus::Uploading) => ("上传中…", t.warn),
            Some(CompareStatus::Recognizing) => ("识别中…", t.warn),
            Some(CompareStatus::Done) => ("已完成", t.success),
            Some(CompareStatus::Error) => ("出错", t.err),
            _ if running(s) => ("识别中…", REC),
            _ => ("等待中", t.faint),
        }
    });
    let scroller = element_ref();

    entrance(
        view()
            .h(px(192.))
            .relative()
            .border_1()
            .border_color(rgb(t.line))
            .bg(t.surface_bg())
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
                        .gap(px(4.))
                        .child(when(
                            move || !error_msg().is_empty(),
                            move || {
                                text(move || crate::i18n::t(&error_msg()).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.err))
                            },
                        ))
                        .child(
                            text(body)
                                .font_family(FONT)
                                .text_size(px(14.))
                                .text_color(rgb(t.muted)),
                        ),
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
                    .rounded(px(4.))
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
    let selected = computed(move || s.prefs.with(|p| p.comparison.slots.get(i).cloned().flatten()));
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
    let disabled = move || s.busy.get().is_some();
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
            s.cancel_active();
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
                            .bg(t.surface_bg())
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
                    move || {
                        dynamic(move || {
                            if let Some(path) = s.comparison.file.get() {
                                let drag_over = signal(false);
                                let name = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| path.display().to_string());
                                let size = std::fs::metadata(&path)
                                    .ok()
                                    .map(|m| crate::model_list::bytes(m.len()))
                                    .unwrap_or_default();
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .px(px(14.))
                                    .py(px(10.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(move || {
                                        rgb(if drag_over.get() { t.accent } else { t.line })
                                    })
                                    .bg(move || {
                                        if drag_over.get() {
                                            rgb(t.soft)
                                        } else {
                                            t.surface_bg()
                                        }
                                    })
                                    .on_file_drag_enter(move |e: &FileDragEvent| {
                                        if !untracked(disabled)
                                            && !crate::workspace::has_sayit_uri(&e.uris)
                                        {
                                            drag_over.set(true);
                                        }
                                    })
                                    .on_file_drag_leave(move || drag_over.set(false))
                                    .on_file_drop(move |e: &FileDropEvent| {
                                        drag_over.set(false);
                                        let sayit_paths =
                                            crate::workspace::collect_sayit_paths(&e.uris);
                                        if !sayit_paths.is_empty() {
                                            crate::workspace::enqueue_sayit_drop(s, sayit_paths);
                                            return;
                                        }
                                        if untracked(disabled) {
                                            return;
                                        }
                                        if let Some(file) = e
                                            .uris
                                            .first()
                                            .and_then(|u| nsh_core::access::file_url_path(u))
                                        {
                                            s.select_media(Page::Models, file);
                                        }
                                    })
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(10.))
                                            .min_w(px(0.))
                                            .flex_1()
                                            .child(glyph(
                                                "M9 18V5l12-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM21 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
                                                t.accent,
                                                16.,
                                            ))
                                            .child(
                                                view()
                                                    .min_w(px(0.))
                                                    .flex_1()
                                                    .gap(px(2.))
                                                    .child(line(name, 13., t.fg).truncate())
                                                    .when(!size.is_empty(), |v| {
                                                        v.child(line(size, 11.5, t.subtle))
                                                    }),
                                            ),
                                    )
                                    .child(
                                        secondary("更换文件", move || {
                                            s.file(Page::Models);
                                        })
                                        .disabled(disabled),
                                    )
                            } else {
                                dropzone(s, Page::Models, false).disabled(disabled)
                            }
                        })
                    },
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
        .child(when(
            move || !s.comparison.global_error.with(String::is_empty),
            move || {
                view()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.err))
                    .bg(t.surface_bg())
                    .child(
                        text(move || crate::i18n::t(&s.comparison.global_error.get()).into_owned())
                            .font_family(FONT)
                            .text_size(px(12.5))
                            .text_color(rgb(t.err)),
                    )
            },
        ))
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
                        .child(line(
                            "支持本地、云端与插件识别模型同场对比；包含云端模型时可能产生服务商费用。",
                            12.,
                            t.subtle,
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_cell_body_separates_finals_and_partial_with_newline() {
        assert_eq!(format_cell_body("", ""), "—");
        assert_eq!(format_cell_body("", "正在说"), "正在说");
        assert_eq!(format_cell_body("第一句", ""), "第一句");
        assert_eq!(format_cell_body("第一句", "第二句草稿"), "第一句\n第二句草稿");
    }
}
