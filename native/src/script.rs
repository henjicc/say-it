use super::*;
use crate::picker::{Picker, dropdown};
use application::Recognition;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use std::path::Path;

const FORMATS: [&str; 5] = ["txt", "md", "srt", "vtt", "lrc"];
pub const IMPORT: &str = "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5";
const PASTE: &str = "M8 4H4v17h6M16 4h4v4M8 2h8v4H8zM13 11h9v11h-9z";

fn read(path: &Path, data: &Path) -> Result<String, String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("文稿文件不可用：{e}"))?;
    let inside = match data.canonicalize() {
        Ok(root) => path.starts_with(root),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(format!("无法确认数据目录：{e}")),
    };
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if inside || !FORMATS.contains(&ext.as_str()) {
        return Err("请选择应用数据目录以外的 TXT、MD、SRT、VTT 或 LRC 文稿".into());
    }
    let meta = path.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 5 * 1024 * 1024 {
        return Err("请选择不超过 5 MB 的文稿文件".into());
    }
    let value = std::fs::read_to_string(path).map_err(|e| format!("读取 UTF-8 文稿失败：{e}"))?;
    body(&ext, value.trim_start_matches('\u{feff}'))
}

fn body(ext: &str, value: &str) -> Result<String, String> {
    let text = match ext {
        "srt" | "vtt" => application::parse_subtitles(value)?
            .into_iter()
            .map(|cue| cue.text.replace('\u{2028}', "\n"))
            .collect::<Vec<_>>()
            .join("\n"),
        "lrc" => {
            let tag = fancy_regex::Regex::new(
                r"\[(?:\d+:\d+(?:[.:]\d+)?|[A-Za-z]+:[^\]\r\n]*)\]|<\d+:\d+(?:[.:]\d+)?>",
            )
            .map_err(|e| e.to_string())?;
            tag.replace_all(value, "")
                .lines()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => value.to_owned(),
    };
    if text.trim().is_empty() {
        return Err("未在文件中找到文稿正文".into());
    }
    Ok(text)
}

async fn import() -> Result<Option<String>, String> {
    let dialog = OpenDialog::files().filter(FileFilter::new("文稿文件", FORMATS));
    let Some(path) = pick_paths(dialog).await?.and_then(|v| v.into_iter().next()) else {
        return Ok(None);
    };
    let data = nsh_core::element::data_dir().ok_or("找不到应用数据目录")?;
    nsh_core::element::blocking(move || read(&path, &data))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

pub(crate) fn import_path(s: Studio, path: std::path::PathBuf) {
    if s.preview {
        return;
    }
    if s.page_locked_untracked(Page::Captions) {
        s.message.set("请先结束当前任务".into());
        return;
    }
    let Some(data) = nsh_core::element::data_dir() else {
        s.message.set("找不到应用数据目录".into());
        return;
    };
    let before = s.script.get_untracked();
    s.spawn_app(async move {
        let result = nsh_core::element::blocking(move || read(&path, &data))
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
        match result {
            Ok(text)
                if s.script.try_get() == Some(before)
                    && s.page_locked_try(Page::Captions) == Some(false) =>
            {
                let _ = s.script.try_set(text);
            }
            Ok(_) => {
                let _ = s.message.try_set("文稿已更改或正在处理，请重试".into());
            }
            Err(e) => {
                let _ = s.message.try_set(e);
            }
        }
    });
}

pub fn load_row(s: Studio) -> View {
    let t = theme();
    row(
        "文稿对齐",
        dynamic(move || {
            let count = s
                .script
                .with(|v| v.lines().filter(|v| !v.trim().is_empty()).count());
            let label = if count > 0 {
                format!("已载入 {count} 行")
            } else {
                "编辑".into()
            };
            let unavailable = count == 0 && !can_align(s);
            let color = if unavailable { t.faint } else { t.muted };
            view()
                .flex_row()
                .items_center()
                .child(
                    action(&label, move || s.modal.set(Some((Page::Captions, 7))))
                        .gap(px(6.))
                        .disabled(move || unavailable || s.page_locked(Page::Captions))
                        .child(glyph(panels::EDIT, color, 14.))
                        .child(line(label, 13., color)),
                )
                .when(count > 0, |v| {
                    v.child(
                        tool("清空文稿", CLOSE, move || s.script.set(String::new()))
                            .disabled(move || s.page_locked(Page::Captions)),
                    )
                })
        }),
    )
    .tooltip(tooltip_box(dynamic(move || {
        line(
            if can_align(s) {
                "导入或粘贴原始文稿，按音频自动匹配每句起止时间并生成精准字幕。"
            } else {
                "当前模型不支持逐字时间戳"
            },
            12.,
            t.fg,
        )
    })))
}

fn can_align(s: Studio) -> bool {
    s.prefs
        .with(application::Preferences::file_asr_supports_word_timing)
}

pub fn disabled(s: Studio) -> bool {
    s.script.with(|v| v.trim().is_empty()) || !can_align(s)
}

pub fn form(s: Studio, modal: bool) -> View {
    let t = theme();
    let error = signal(String::new());
    let locked = move || s.page_locked(Page::Captions);
    let load = move |paste: bool| {
        if s.preview || s.page_locked_untracked(Page::Captions) {
            return;
        }
        let before = s.script.get_untracked();
        error.set(String::new());
        s.spawn_app(async move {
            let result = if paste {
                let text = nsh_core::element::clipboard_text().await;
                if text.trim().is_empty() {
                    Err("剪贴板里没有文本内容".into())
                } else {
                    Ok(Some(text))
                }
            } else {
                import().await
            };
            if error.try_get().is_none() {
                return;
            }
            match result {
                Ok(Some(text))
                    if s.script.try_get() == Some(before)
                        && s.page_locked_try(Page::Captions) == Some(false) =>
                {
                    let _ = s.script.try_set(text);
                }
                Ok(Some(_)) => {
                    let _ = error.try_set("文稿已更改或正在处理，请重试".into());
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = error.try_set(e);
                }
            }
        });
    };
    let control = move |label: &str, icon: &str, paste: bool| {
        action(label, move || {
            load(paste);
        })
        .gap(px(6.))
        .h(px(28.))
        .disabled(locked)
        .when(modal, secondary_face)
        .child(glyph(icon, t.muted, 14.))
        .child(line(label, 12.5, t.fg))
    };
    view()
        .flex_col()
        .when(modal, |v| v.flex_1().min_h(px(0.)))
        .when(!modal, |v| {
            v.child(dropdown(s, Picker::Asr(Recognition::File)))
                .child(when(
                    move || !can_align(s),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .py(px(4.))
                            .child(
                                line("当前模型不支持逐字时间戳，请切换识别模型或配置 API Key", 12., t.err)
                                    .flex_1(),
                            )
                            .child(secondary("前往模型", move || {
                                if s.try_go(Page::Models) {
                                    s.tab.set(0);
                                }
                            }))
                    },
                ))
                .child(
                    view()
                        .mt(px(30.))
                        .child(panels::dropzone(s, Page::Captions, false)),
                )
                .child(when(
                    move || {
                        s.media(Page::Captions).with(Option::is_some)
                            || s.busy.get().is_some_and(|v| v.0 == Page::Captions)
                            || s.file_busy.get() == Some(Page::Captions)
                    },
                    move || {
                        view()
                            .mt(px(10.))
                            .items_end()
                            .child(panels::primary(s, Page::Captions, 7))
                    },
                ))
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .when(modal, |v| {
                    v.px(px(20.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(rgb(t.line))
                        .child(control("导入", IMPORT, false))
                        .child(control("粘贴", PASTE, true))
                        .child(view().flex_1())
                        .child(
                            crate::widgets::danger_icon_text_button(
                                "清空",
                                "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
                                13.5,
                                move || {
                                    s.script.set(String::new());
                                    error.set(String::new())
                                },
                            )
                            .disabled(move || locked() || s.script.with(String::is_empty)),
                        )
                })
                .when(!modal, |v| {
                    v.mt(px(28.))
                        .justify_between()
                        .child(line("文稿", 12., t.muted))
                        .child(control("导入文稿", IMPORT, false))
                }),
        )
        .child(
            editor(
                "文稿",
                if modal {
                    "每行一句粘贴或导入完整口播文稿，对齐时将按音频自动匹配每句起止时间…"
                } else {
                    "把文稿粘贴到这里，一行一句，字幕文本将完全按照文稿输出。\n空行会被自动忽略。"
                },
                176.,
                move || s.script.get(),
                move |v| {
                    s.script.set(v.to_owned());
                    error.set(String::new())
                },
            )
            .disabled(locked)
            .bg(if modal { t.overlay_bg() } else { t.canvas_bg() })
            .border_color(rgba(0))
            .text_color(rgb(t.muted))
            .px(px(if modal { 20. } else { 0. }))
            .py(px(if modal { 16. } else { 12. }))
            .when(modal, |v| v.flex_1().min_h(px(0.))),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .when(modal, |v| {
                    v.px(px(20.))
                        .py(px(12.))
                        .border_t_1()
                        .border_color(rgb(t.line))
                })
                .child(
                    text(move || crate::i18n::t(&error.get()).into_owned())
                        .text_color(rgb(t.err))
                        .text_size(px(12.))
                        .flex_1()
                        .truncate(),
                )
                .when(modal, |v| {
                    v.child(button("完成", true, move || s.modal.set(None)).h(px(26.)))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_script_import_extracts_only_body() {
        assert_eq!(
            body("vtt", "WEBVTT\n\n1\n00:01.000 --> 00:02.000\n示例\n正文").unwrap(),
            "示例\n正文"
        );
        assert_eq!(
            body(
                "lrc",
                "[ar:示例]\n[00:01.00][01:02.00]第一<00:01.30>句\n[00:03.00]第二句"
            )
            .unwrap(),
            "第一句\n第二句"
        );
        assert!(body("lrc", "[ti:标题]").is_err());
    }
}
