//! 动态上下文：听写过程中跟着用户的操作补充上下文——切换窗口、窗口内容变化（滚动、打开图片）、
//! 选中文字、鼠标停留或绕圈指着某处。这里是与平台无关的判定和排版，采集在 `dynamic_monitor.rs`。
#![cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
use std::collections::HashSet;

use serde::Serialize;

#[path = "pointing.rs"]
mod pointing;
pub(crate) use pointing::*;
use super::normalize::truncate_chars;

/// 说话过程中发生的一件事，`at_ms` 从开始录音算起。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DynamicEntry {
    pub(crate) at_ms: u64,
    pub(crate) kind: DynamicKind,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub(crate) enum DynamicKind {
    /// 切到了另一个窗口，或同一窗口的内容明显变了。`lines` 是这一刻窗口里的文字。
    Window {
        switched: bool,
        app_name: String,
        window_title: Option<String>,
        lines: Vec<String>,
    },
    /// 用户手动选中的文字。
    Selection { text: String },
    /// 鼠标停留或绕圈处的文字。`exact` 为真表示按坐标直接读到的原文或控件名称，为假是截图识别的；
    /// `intentional` 为真表示用户主动绕圈指示，普通移动停顿为假（只作上下文参考，不往正文插括号）。
    Pointer {
        text: String,
        exact: bool,
        intentional: bool,
    },
}

/// 整段动态上下文的字数上限。选中和指着的文字排在前面，超出时先丢最早的窗口文字。
pub(crate) const DYNAMIC_MAX_CHARS: usize = 1_500;
/// 每个窗口快照最多保留的新文字。
const WINDOW_ENTRY_CHARS: usize = 500;
/// 选中、指着的文字各自的上限。
const SNIPPET_CHARS: usize = 200;
const HEADER: &str = "说话时的操作（秒数从开始说话算起；说“这个”“这里”时多半指同一时刻选中或鼠标指着的内容）：";

/// 排成提示词里的一段。`seen` 是基础上下文里已有的文字（选中文字和窗口文字行），重复的不再写。
pub(crate) fn format_entries(entries: &[DynamicEntry], seen: &[String]) -> String {
    let mut seen: HashSet<String> = seen.iter().map(|line| line.trim().to_string()).collect();
    let mut lines: Vec<(bool, String)> = Vec::new();
    // 每处指向：（各次时间，最完整的那次文字，在 lines 里的位置）。
    let mut pointers: Vec<(Vec<u64>, String, usize)> = Vec::new();
    for entry in entries {
        let at = format!("[{:.1}秒]", entry.at_ms as f64 / 1000.0);
        let line = match &entry.kind {
            DynamicKind::Window { switched, app_name, window_title, lines: text } => {
                let fresh: Vec<&str> = text
                    .iter()
                    .map(|line| line.trim())
                    .filter(|line| !line.is_empty() && seen.insert(line.to_string()))
                    .collect();
                let title = window_title
                    .as_deref()
                    .filter(|title| !title.is_empty())
                    .map(|title| format!("「{title}」"))
                    .unwrap_or_default();
                let head = match switched {
                    true => format!("{at} 切换到 {app_name}{title}"),
                    false if fresh.is_empty() => continue,
                    false => format!("{at} {app_name}{title} 的内容变了"),
                };
                match fresh.is_empty() {
                    true => (true, head),
                    false => (
                        true,
                        format!("{head}，可见文字：{}", truncate_chars(&fresh.join(" / "), WINDOW_ENTRY_CHARS).0),
                    ),
                }
            }
            // 开始说话前就选中的那段已经在上下文里了，松开 Shift 等又读到它时不再写。
            DynamicKind::Selection { text } if !seen.insert(text.trim().to_string()) => continue,
            DynamicKind::Selection { text } => {
                (false, format!("{at} 选中：{}", truncate_chars(text.trim(), SNIPPET_CHARS).0))
            }
            // 同一处停住几次，每次截到的字常差一两个：几乎相同的合成一行，列出每次的时间。
            DynamicKind::Pointer { text, .. } => {
                let text = text.trim();
                match pointers.iter_mut().find(|(_, known, _)| similar(known, text)) {
                    Some((times, known, _)) => {
                        times.push(entry.at_ms);
                        if meaningful_chars(text) > meaningful_chars(known) {
                            *known = text.to_string();
                        }
                    }
                    None => pointers.push((vec![entry.at_ms], text.to_string(), lines.len())),
                }
                (false, String::new())
            }
        };
        lines.push(line);
    }
    for (times, text, index) in pointers {
        let times = times.iter().map(|at| format!("{:.1}秒", *at as f64 / 1000.0)).collect::<Vec<_>>();
        lines[index].1 = format!("[{}] 鼠标指着：{}", times.join("、"), truncate_chars(&text, SNIPPET_CHARS).0);
    }
    lines.retain(|(_, line)| !line.is_empty());
    if lines.is_empty() {
        return String::new();
    }
    let total = |lines: &[(bool, String)]| {
        HEADER.chars().count() + lines.iter().map(|(_, line)| line.chars().count() + 1).sum::<usize>()
    };
    while total(&lines) > DYNAMIC_MAX_CHARS {
        match lines.iter().position(|(window, _)| *window) {
            Some(index) => {
                lines.remove(index);
            }
            None => break,
        }
    }
    let body = lines.into_iter().map(|(_, line)| line).collect::<Vec<_>>().join("\n");
    truncate_chars(&format!("{HEADER}\n{body}"), DYNAMIC_MAX_CHARS).0
}

/// 两段指向文字几乎相同：去掉空白和标点后一段包含另一段，或相邻两字的组合有六成以上相同。
fn similar(a: &str, b: &str) -> bool {
    let normalize = |text: &str| -> Vec<char> {
        text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    };
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    let (shorter, longer) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    if longer.windows(shorter.len()).any(|window| window == shorter.as_slice()) {
        return true;
    }
    let pairs = |chars: &[char]| chars.windows(2).map(|pair| (pair[0], pair[1])).collect::<Vec<_>>();
    let (left, mut right) = (pairs(&a), pairs(&b));
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let total = left.len() + right.len();
    let shared = left
        .iter()
        .filter(|pair| match right.iter().position(|other| other == *pair) {
            Some(index) => {
                right.swap_remove(index);
                true
            }
            None => false,
        })
        .count();
    shared * 2 * 10 >= total * 6
}

/// 缩略图（灰度）里明显变了的像素占比超过这个值才算窗口内容变了：输入框里多几个字、
/// 光标闪烁、听写胶囊的波形都不该算。
#[cfg_attr(not(windows), allow(dead_code))]
const CHANGED_FRACTION: f64 = 0.06;
#[cfg_attr(not(windows), allow(dead_code))]
const PIXEL_DELTA: u8 = 24;

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn thumbnail_changed(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return true;
    }
    let changed = a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > PIXEL_DELTA).count();
    changed as f64 / a.len() as f64 > CHANGED_FRACTION
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(at_ms: u64, switched: bool, lines: &[&str]) -> DynamicEntry {
        DynamicEntry {
            at_ms,
            kind: DynamicKind::Window {
                switched,
                app_name: "Chrome".into(),
                window_title: Some("文档".into()),
                lines: lines.iter().map(|line| line.to_string()).collect(),
            },
        }
    }

    #[test]
    fn entries_skip_text_already_on_screen_and_keep_selection_and_pointer() {
        let text = format_entries(
            &[
                window(1200, true, &["标题", "新段落"]),
                window(2500, false, &["新段落"]),
                DynamicEntry { at_ms: 3000, kind: DynamicKind::Selection { text: " 选中的字 ".into() } },
                DynamicEntry { at_ms: 4100, kind: DynamicKind::Pointer { text: "导出设置".into(), exact: true, intentional: false } },
            ],
            &["标题".into()],
        );
        assert_eq!(
            text,
            format!(
                "{HEADER}\n[1.2秒] 切换到 Chrome「文档」，可见文字：新段落\n[3.0秒] 选中：选中的字\n[4.1秒] 鼠标指着：导出设置"
            )
        );
        assert_eq!(format_entries(&[], &[]), "");
    }

    #[test]
    fn oldest_window_text_is_dropped_first_when_over_budget() {
        let long = "字".repeat(WINDOW_ENTRY_CHARS);
        let mut entries: Vec<DynamicEntry> = (0..5)
            .map(|index| window(index * 1000, true, &[&format!("{index}{long}")]))
            .collect();
        entries.push(DynamicEntry { at_ms: 9000, kind: DynamicKind::Selection { text: "保留".into() } });
        let text = format_entries(&entries, &[]);
        assert!(text.chars().count() <= DYNAMIC_MAX_CHARS);
        assert!(!text.contains("[0.0秒]"));
        assert!(text.contains("[4.0秒]"));
        assert!(text.ends_with("[9.0秒] 选中：保留"));
    }

    #[test]
    fn nearly_identical_pointings_merge_into_one_line_with_every_time() {
        let pointer = |at_ms: u64, text: &str| DynamicEntry { at_ms, kind: DynamicKind::Pointer { text: text.into(), exact: false, intentional: false } };
        let text = format_entries(
            &[
                pointer(3_600, "费，segment-edit 每张 $0.02；我接下来写这"),
                pointer(5_800, "segment-map 免费"),
                pointer(7_000, "费，segment-edit 每张$0.02；我接下来写这两"),
            ],
            &[],
        );
        assert_eq!(
            text,
            format!("{HEADER}\n[3.6秒、7.0秒] 鼠标指着：费，segment-edit 每张$0.02；我接下来写这两\n[5.8秒] 鼠标指着：segment-map 免费")
        );
        assert!(!similar("segment-map 免费", "segment-edit 每张"));
    }

    #[test]
    fn small_changes_do_not_count_as_new_content() {
        let base = vec![100u8; 1000];
        let mut caret = base.clone();
        caret[..20].fill(255);
        assert!(!thumbnail_changed(&base, &caret));
        let mut scrolled = base.clone();
        scrolled[..200].fill(0);
        assert!(thumbnail_changed(&base, &scrolled));
        assert!(thumbnail_changed(&base, &base[..10]));
    }
}
