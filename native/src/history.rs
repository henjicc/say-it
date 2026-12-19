use crate::{
    application::Page,
    picker::{HISTORY_STATUS, HISTORY_TYPES, Picker, dropdown},
    state::Studio,
    widgets::*,
};
use chrono::{Local, TimeZone};
use nsh_core::{prelude::*, storage::Storage};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::correction::classify_correction;
#[path = "expression.rs"]
mod expression;
#[cfg(windows)]
pub(crate) fn preview_learning(s: Studio, mode: &str) {
    expression::preview(s, mode)
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
enum Learning {
    #[default]
    None,
    Pending,
    Active,
    Disabled,
}

const KEY: &str = "dictation-history";
const LIMIT: usize = 100;
const PAGE_SIZE: usize = 30;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    id: Uuid,
    kind: String,
    status: String,
    pub text: String,
    pub created_at: i64,
    pub spoken_ms: u64,
    pub source: String,
    pub original: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_name: String,
    learning: Learning,
    pairs: Vec<(String, String)>,
    #[serde(skip)]
    transient: bool,
    #[cfg(windows)]
    #[serde(skip)]
    pub question_service: Option<crate::application::Service>,
}
impl Record {
    pub fn new(kind: &str, status: &str, text: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: kind.into(),
            status: status.into(),
            text,
            created_at: Local::now().timestamp(),
            spoken_ms: 0,
            source: String::new(),
            original: String::new(),
            app_name: String::new(),
            learning: Learning::None,
            pairs: vec![],
            transient: true,
            #[cfg(windows)]
            question_service: None,
        }
    }
    pub(crate) fn is_persisted_dictation(&self) -> bool {
        !self.transient && self.kind == Page::Dictation.name() && self.status == "已完成"
    }
    #[cfg(test)]
    pub(crate) fn mark_persisted(&mut self) {
        self.transient = false;
    }
    pub fn edit(&mut self, next: String) {
        if self.text == next {
            return;
        }
        if self.original.is_empty() {
            self.original = std::mem::take(&mut self.text);
        }
        self.text = next;
        if self.original == self.text {
            self.original.clear()
        }
        self.learning = Learning::None;
        self.pairs.clear();
        if self.kind == Page::Dictation.name()
            && !self.original.is_empty()
            && self.original.len().max(self.text.len()) <= 4096
        {
            let result = classify_correction(&self.original, &self.text);
            if result.kind == "lexical" {
                self.pairs = result
                    .candidates
                    .into_iter()
                    .map(|c| (c.before, c.after))
                    .collect();
                self.learning = Learning::Pending;
            }
        }
    }
    fn matches(&self, kind: usize, status: usize, query: &str) -> bool {
        (kind == 0 || self.kind == HISTORY_TYPES[kind])
            && (status == 0 || self.status == HISTORY_STATUS[status])
            && (query.is_empty()
                || [&self.text, &self.source, &self.original]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query)))
    }
}

#[derive(Clone, Copy)]
pub struct History {
    items: Signal<Vec<Record>>,
    profile: expression::Profile,
    writable: bool,
}
fn encode(entries: &[Record]) -> Result<String, String> {
    let saved: Vec<_> = entries.iter().filter(|e| !e.transient).collect();
    let data = serde_json::to_string(&saved).map_err(|e| e.to_string())?;
    // NSH 的整个应用共用 5 MiB，给词库和其他偏好留出空间。
    if data.len() > 2 * 1024 * 1024 {
        return Err("听写历史已满，请先清理部分记录".into());
    }
    Ok(data)
}
impl History {
    #[cfg(windows)]
    pub fn questions(self) -> Vec<sayit_overlay_core::answer::HistoryItem> {
        self.items.with_untracked(|items| {
            items
                .iter()
                .filter(|r| r.question_service.is_some() && !r.text.is_empty())
                .map(|r| sayit_overlay_core::answer::HistoryItem {
                    id: r.id.to_string(),
                    time_label: Local
                        .timestamp_opt(r.created_at, 0)
                        .single()
                        .map(|t| t.format("%m/%d %H:%M").to_string())
                        .unwrap_or_default(),
                    title: r.source.chars().take(34).collect(),
                    preview: r.text.chars().take(140).collect(),
                })
                .collect()
        })
    }
    #[cfg(windows)]
    pub fn question(self, id: &str) -> Option<Record> {
        let id = Uuid::parse_str(id).ok()?;
        self.items.with_untracked(|items| {
            items
                .iter()
                .find(|r| r.id == id && r.question_service.is_some())
                .cloned()
        })
    }
    pub fn generating_profile(self) -> bool {
        self.profile.running.get()
    }
    pub fn new(persist: bool, message: Signal<String>) -> Self {
        let loaded = if persist {
            Storage::get_item(KEY)
        } else {
            None
        };
        let (items, writable) = match loaded.map(|raw| serde_json::from_str(&raw)).transpose() {
            Ok(entries) => (entries.unwrap_or_default(), persist),
            Err(e) => {
                message.set(format!("无法读取听写历史，已暂停保存：{e}"));
                (Vec::new(), false)
            }
        };
        let items = signal(items);
        Self {
            items,
            profile: expression::Profile::new(items, message),
            writable,
        }
    }
    fn commit(&self, items: Vec<Record>, write: bool, message: Signal<String>) -> bool {
        if write {
            if !self.writable {
                message.set("听写历史不可写，未修改已有记录".into());
                return false;
            }
            if let Err(e) = encode(&items)
                .and_then(|data| Storage::set_item(KEY, data).map_err(|e| e.to_string()))
            {
                message.set(format!("历史保存失败：{e}"));
                return false;
            }
        }
        if !self.profile.draft.with_untracked(String::is_empty)
            && self
                .items
                .with_untracked(|v| expression::Evidence::collect(v))
                != expression::Evidence::collect(&items)
        {
            self.profile.draft.set(String::new())
        }
        self.items.set(items);
        true
    }
    pub fn insert(self, mut entry: Record, persist: bool, message: Signal<String>) {
        entry.transient = !persist;
        let mut items = self.items.get_untracked();
        items.insert(0, entry);
        let items_are_transient = !persist;
        let mut count = 0;
        items.retain(|record| {
            if record.transient != items_are_transient {
                return true;
            }
            count += 1;
            count <= LIMIT
        });
        self.commit(items, persist, message);
    }
    pub(crate) fn snapshot_for_mcp(self) -> Vec<Record> {
        self.items.with_untracked(|items| {
            items
                .iter()
                .filter(|r| r.is_persisted_dictation())
                .cloned()
                .collect()
        })
    }
    pub(crate) fn track_for_mcp(self) -> Vec<Record> {
        self.items.with(|items| {
            items
                .iter()
                .filter(|r| r.is_persisted_dictation())
                .cloned()
                .collect()
        })
    }
    pub fn active(self) -> Vec<(String, String)> {
        self.items.with_untracked(|items| active_rules(items))
    }
    fn update(self, id: Uuid, message: Signal<String>, f: impl FnOnce(&mut Record)) -> bool {
        let mut items = self.items.get_untracked();
        if let Some(entry) = items.iter_mut().find(|e| e.id == id) {
            f(entry);
            let save = !entry.transient;
            return self.commit(items, save, message);
        }
        false
    }
    fn remove(self, id: Option<Uuid>, message: Signal<String>) {
        let mut items = self.items.get_untracked();
        let mut write = false;
        items.retain(|entry| {
            let remove = id.is_none_or(|v| v == entry.id);
            write |= remove && !entry.transient;
            !remove
        });
        self.commit(items, write, message);
    }
    pub fn reset_all(self) {
        Storage::remove_item(KEY);
        self.profile.draft.set(String::new());
        self.items.set(Vec::new());
    }
}

fn deletion(s: Studio, id: Option<Uuid>) -> View {
    let confirming = signal(false);
    let label = if id.is_some() {
        "删除"
    } else {
        "清空全部历史"
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(dynamic(move || {
            if confirming.get() {
                view()
                    .flex_row()
                    .gap(px(4.))
                    .flex_wrap()
                    .child(line(
                        if id.is_some() {
                            "将删除本条记录及对应规则，无法撤销。"
                        } else {
                            "将清空全部记录及对应规则，无法撤销。单独保存的表达偏好会保留。"
                        },
                        12.,
                        RED,
                    ))
                    .child(button("取消", false, move || confirming.set(false)))
                    .child(
                        action("确认删除", move || {
                            confirming.set(false);
                            s.history.remove(id, s.message)
                        })
                        .child(line(
                            if id.is_some() {
                                "确认删除"
                            } else {
                                "确认清空全部历史"
                            },
                            12.,
                            RED,
                        )),
                    )
            } else if id.is_some() {
                tool(
                    label,
                    "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
                    move || confirming.set(true),
                )
            } else {
                action(label, move || confirming.set(true))
                    .h(px(28.))
                    .child(line(label, 12., RED))
            }
        }))
}

pub const SETTINGS_DIALOG: (Page, usize) = (Page::Settings, 14);

pub fn settings(s: Studio, pro: bool) -> View {
    let label = "保存历史";
    view()
        .child(group("本地历史"))
        .child(toggle(
            "本次运行保留历史",
            move || s.prefs.with(|p| p.history),
            move || s.prefs.update(|p| p.history = !p.history),
        ))
        .child(
            row(
                label,
                switch(
                    label,
                    move || s.prefs.with(|p| p.history && p.save_history),
                    move || s.prefs.update(|p| p.save_history = !p.save_history),
                )
                .disabled(move || !s.history.writable || !s.prefs.with(|p| p.history)),
            )
            .tooltip(line(
                "开启后，在测试版本机目录保存最近 100 条新听写文字。关闭后停止保存，已有记录保留。",
                12.,
                theme().fg,
            )),
        )
        .when(pro, |v| v.child(group("清理")))
        .child(row("全部历史", deletion(s, None)).tooltip(line(
            "确认后删除测试版的全部历史记录，无法撤销。会议录音文件保留。",
            12.,
            theme().fg,
        )))
}

fn duration_text(ms: u64) -> String {
    let minutes = (ms + 30_000) / 60_000;
    if minutes < 60 {
        format!("{minutes} 分钟")
    } else {
        format!("{} 小时 {} 分", minutes / 60, minutes % 60)
    }
}
fn usage(records: &[Record]) -> String {
    let (mut n, mut chars, mut spoken, mut saved) = (0, 0, 0, 0);
    for e in records
        .iter()
        .filter(|r| r.kind == Page::Dictation.name() && r.status == "已完成")
    {
        let text = if e.original.is_empty() {
            &e.text
        } else {
            &e.original
        };
        n += 1;
        chars += text.chars().filter(|v| !v.is_whitespace()).count();
        let cjk = text
            .chars()
            .filter(|v| matches!(*v as u32,0x3400..=0x9fff|0xf900..=0xfaff))
            .count();
        let words = text
            .split_whitespace()
            .filter(|word| word.chars().any(|c| c.is_ascii_alphabetic()))
            .count();
        spoken += e.spoken_ms;
        saved += ((cjk + words) as u64 * 1500).saturating_sub(e.spoken_ms);
    }
    format!(
        "成功 {n} 次 · 输出 {chars} 字 · 口述 {} · 估算节省 {}",
        duration_text(spoken),
        duration_text(saved)
    )
}

fn active_rules(records: &[Record]) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    records
        .iter()
        .filter(|e| e.learning == Learning::Active)
        .flat_map(|e| &e.pairs)
        .filter(|(before, _)| seen.insert(before))
        .cloned()
        .collect()
}
fn learning(s: Studio) -> View {
    let t = theme();
    view().gap(px(8.)).child(dynamic(move ||{
        let (summary,rules)=s.history.items.with(|items|{
            let active=active_rules(items).len();
            let pending=items.iter().filter(|e|e.learning==Learning::Pending).count();
            let evidence=expression::Evidence::collect(items);
            let (samples,entries)=(evidence.samples,evidence.entries);
            let mut seen=std::collections::HashSet::new();
            let rules=items.iter().filter(|e|matches!(e.learning,Learning::Active|Learning::Disabled))
                .map(|e|{
                let label=e.pairs.iter().map(|(before,after)|{
                    if e.learning==Learning::Active && !seen.insert(before){format!("{before} → {after}（以较新记录为准）")}else{format!("{before} → {after}")}
                }).collect::<Vec<_>>().join("、");
                (e.id,e.learning,label)
            }).collect::<Vec<_>>();
            (format!("{active} 条生效规则   ·   {pending} 条待处理   ·   {samples} 条有效证据 / {entries} 次语音输入"),rules)
        });
        view().gap(px(10.))
            .child(line("个性化学习",12.,t.muted).font_weight(FontWeight::MEDIUM))
            .child(view().flex_row().items_center().gap(px(8.)).py(px(8.))
                .child(glyph("M12 5C9-1 4 4 5 7C0 8 1 13 3 15C1 20 8 24 12 20M12 5C15-1 20 4 19 7C24 8 23 13 21 15C23 20 16 24 12 20V5M7 10q4 1 5 5m0 0q1-4 5-5",t.subtle,14.))
                .child(line(summary,12.,t.subtle).min_w(px(0.)).flex_1())
                .tooltip(line("在历史里修正听写文字，确认后用于本机听写。删除记录会一并移除对应规则。",12.,t.fg)))
            .child(expression::panel(s))
            .children(rules.into_iter().map(move|(id,mode,pairs)|{
                let active=mode==Learning::Active;
                view().flex_row().items_center().gap(px(8.))
                    .child(raw_line(pairs,13.,t.fg).min_w(px(0.)).flex_1())
                    .child(button(if active{"停用"}else{"启用"},false,move||{s.history.update(id,s.message,|entry|entry.learning=if active{Learning::Disabled}else{Learning::Active});}))
                    .child(button("移除规则",false,move||{s.history.update(id,s.message,|e|e.learning=Learning::Pending);}))
            }))
    }))
}
fn pair_text(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(a, b)| format!("{a} → {b}"))
        .collect::<Vec<_>>()
        .join("、")
}

fn disclosure(s: Studio, label: &'static str, value: String) -> View {
    let shown = signal(false);
    let t = theme();
    view()
        .child(
            action(label, move || {
                reveal();
                shown.update(|v| *v = !*v)
            })
            .px(px(0.))
            .justify_start()
            .child(
                view()
                    .transition_transform()
                    .duration(duration(FAST))
                    .rotate(move || deg(if shown.get() { 90. } else { 0. }))
                    .child(glyph(NEXT, t.subtle, 14.)),
            )
            .child(line(label, 13., t.subtle)),
        )
        .child(dynamic(move || {
            if !shown.get() {
                return view();
            }
            let copy = value.clone();
            view()
                .flex_row()
                .gap(px(8.))
                .child(raw_line(value.clone(), 13., t.fg).flex_1().min_w(px(0.)))
                .child(copy_button(move || copy.clone(), s.message))
        }))
}

#[derive(Clone, Copy)]
struct Draft {
    id: Signal<Option<Uuid>>,
    text: Signal<String>,
}
fn article(s: Studio, record: Record, draft: Draft) -> View {
    let t = theme();
    let id = record.id;
    let editing = draft.id;
    let value = draft.text;
    let current = record.text.clone();
    let timestamp = Local
        .timestamp_opt(record.created_at, 0)
        .single()
        .map(|v| v.format("%Y/%m/%d %H:%M").to_string())
        .unwrap_or_default();
    let kind = record.kind;
    let question = kind == crate::engine::Task::Ask.usage();
    let status = record.status;
    let original = record.original;
    let source = record.source;
    let pending = record.learning == Learning::Pending;
    let description = pair_text(&record.pairs);
    view()
        .py(px(12.))
        .gap(px(8.))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .child(raw_line(
                    format!(
                        "{}   ·   {}",
                        crate::i18n::t(&kind),
                        crate::i18n::t(&status)
                    ),
                    12.,
                    t.subtle,
                ))
                .child(line(timestamp, 12., t.subtle)),
        )
        .child(dynamic(move || {
            if editing.get() == Some(id) {
                let old = current.clone();
                return view()
                    .gap(px(8.))
                    .child(editor(
                        "编辑记录",
                        "输入文本",
                        100.,
                        move || value.get(),
                        move |v| value.set(v.into()),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .gap(px(6.))
                            .child(
                                button("保存", true, move || {
                                    if s.history
                                        .update(id, s.message, |e| e.edit(value.get_untracked()))
                                    {
                                        editing.set(None)
                                    }
                                })
                                .disabled(move || value.with(|v| v.trim().is_empty())),
                            )
                            .child(button("取消", false, move || {
                                value.set(old.clone());
                                editing.set(None)
                            })),
                    );
            }
            let copy = current.clone();
            let send = current.clone();
            let edit = current.clone();
            let mut body = view().gap(px(6.)).child(line(
                if current.is_empty() {
                    "未获得识别文字".into()
                } else {
                    current.clone()
                },
                13.,
                t.fg,
            ));
            if !original.is_empty() {
                body = body.child(disclosure(s, "系统输出", original.clone()));
            }
            if !source.is_empty() && source != current && source != original {
                body = body.child(disclosure(
                    s,
                    if question { "提问" } else { "识别原文" },
                    source.clone(),
                ));
            }
            if pending {
                body = body.child(line(description.clone(), 13., t.subtle)).child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            button("确认学习", true, move || {
                                s.history
                                    .update(id, s.message, |e| e.learning = Learning::Active);
                            })
                            .tooltip(line(
                                "在以后的本机听写中应用上面的替换。",
                                12.,
                                t.fg,
                            )),
                        )
                        .child(button("仅保留记录", false, move || {
                            s.history
                                .update(id, s.message, |e| e.learning = Learning::None);
                        })),
                );
            }
            body.child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .pt(px(4.))
                    .when(!current.is_empty(), |v| {
                        v.child(copy_button(move || copy.clone(), s.message))
                            .child(
                                tool("编辑", crate::panels::EDIT, move || {
                                    value.set(edit.clone());
                                    editing.set(Some(id))
                                })
                                .disabled(move || editing.get().is_some()),
                            )
                            .child(button("交给助手", false, move || {
                                s.assistant_input(send.clone());
                            }))
                    })
                    .child(deletion(s, Some(id))),
            )
        }))
}

pub fn page(s: Studio) -> View {
    let t = theme();
    let search = signal(String::new());
    let draft = Draft {
        id: signal(None),
        text: signal(String::new()),
    };
    effect(move || {
        if let Some(id) = draft.id.get()
            && !s
                .history
                .items
                .with(|items| items.iter().any(|e| e.id == id))
        {
            draft.id.set(None);
            draft.text.set(String::new())
        }
    });
    let query = signal(String::new());
    let offset = signal(0usize);
    effect(move || {
        let value = search.get().trim().to_lowercase();
        if value.is_empty() {
            query.set(value);
            return;
        }
        spawn(async move {
            timer(std::time::Duration::from_millis(200)).await;
            if search
                .try_get()
                .is_some_and(|v| v.trim().to_lowercase() == value)
            {
                query.try_set(value);
            }
        });
    });
    effect(move || {
        let _ = (query.get(), s.history_kind.get(), s.history_status.get());
        offset.set(0)
    });
    view()
        .gap(px(16.))
        .child(when(
            move || {
                s.history.items.with(|v| {
                    v.iter()
                        .any(|e| e.kind == Page::Dictation.name() && e.status == "已完成")
                })
            },
            move || {
                text(move || {
                    s.history
                        .items
                        .with(|v| crate::i18n::t(&usage(v)).into_owned())
                })
                    .font_family(FONT)
                    .text_size(px(12.))
                    .text_color(rgb(t.subtle))
                    .tooltip(line(
                        "按现有听写记录统计，节省时间按每分钟输入 40 个汉字或英文单词估算。",
                        12.,
                        t.fg,
                    ))
            },
        ))
        .child(learning(s))
        .child(
            view()
                .flex_row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    view()
                        .relative()
                        .flex_1()
                        .min_w(px(160.))
                        .justify_center()
                        .child(
                            editor(
                                "搜索历史",
                                "搜索历史",
                                28.,
                                move || search.get(),
                                move |v| search.set(v.into()),
                            )
                            .pl(px(36.))
                            .py(px(3.))
                            .text_size(px(13.))
                            .rounded(px(6.)),
                        )
                        .child(view().absolute().left(px(12.)).child(glyph(
                            "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                            t.faint,
                            16.,
                        ))),
                )
                .child(dropdown(s, Picker::HistoryStatus))
                .child(dropdown(s, Picker::HistoryType)),
        )
        .child(dynamic(move || {
            let needle = query.get();
            let kind = s.history_kind.get();
            let status = s.history_status.get();
            let (len, start, page) = s.history.items.with(|items| {
                let records = items
                    .iter()
                    .filter(|e| e.matches(kind, status, &needle))
                    .collect::<Vec<_>>();
                let len = records.len();
                let start = offset
                    .get()
                    .min(len.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
                let page = records
                    .into_iter()
                    .skip(start)
                    .take(PAGE_SIZE)
                    .cloned()
                    .collect::<Vec<_>>();
                (len, start, page)
            });
            let range = if len == 0 {
                "暂无记录".to_owned()
            } else {
                format!("{} – {} / {len}", start + 1, (start + PAGE_SIZE).min(len))
            };
            view()
                .gap(px(12.))
                .when(len == 0, |v| {
                    v.child(view().py(px(64.)).items_center().child(line(
                        "没有符合条件的记录",
                        13.,
                        t.subtle,
                    )))
                })
                .children(
                    page.into_iter()
                        .map(move |record| article(s, record, draft)),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .child(line(range, 12., t.subtle))
                        .child(
                            view()
                                .flex_row()
                                .gap(px(8.))
                                .child(
                                    secondary("上一页", move || {
                                        offset.set(start.saturating_sub(PAGE_SIZE))
                                    })
                                    .disabled(start == 0),
                                )
                                .child(
                                    secondary("下一页", move || offset.set(start + PAGE_SIZE))
                                        .disabled(start + PAGE_SIZE >= len),
                                ),
                        ),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrections_only_match_the_original_utterance() {
        let rules = vec![("甲".into(), "乙".into()), ("乙".into(), "丙".into())];
        assert_eq!(crate::engine::correct(&rules, "甲".into()), "乙");
    }
    #[test]
    fn disk_history_omits_session_entries_and_preserves_manual_corrections() {
        let temporary = Record::new("翻译输入", "已完成", "不写入的样本".into());
        let mut saved = Record::new("语音输入", "已完成", "请把侧试报告发给测试组".into());
        saved.transient = false;
        saved.edit("请把测试报告发给测试组".into());
        let json = encode(&[temporary, saved]).unwrap();
        assert!(!json.contains("不写入的样本"));
        let mut records: Vec<Record> = serde_json::from_str(&json).unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].matches(0, 0, "侧试"));
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "侧试"
        );
        records[0].learning = Learning::Active;
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "测试"
        );
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "https://example.org/侧试".into()),
            "https://example.org/侧试"
        );
        records[0].edit("请把侧试报告发给测试组".into());
        assert!(records[0].original.is_empty());
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "侧试"
        )
    }
}
