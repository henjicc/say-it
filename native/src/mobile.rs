//! 触屏入口不引用桌面窗口、全局按键、子进程或桌面音频运行库。
use super::*;
use crate::{
    application::{Preferences, Snippet},
    snippets::{
        ClipboardReadResult, LocalDateTimeParts, MAX_CONTENT_CHARS, MAX_SNIPPETS,
        MAX_TRIGGER_CHARS, classify_nsh_clipboard_read, current_local_datetime,
        normalize_voice_core, render_content_checked, split_aliases, summarize_content,
        template_uses_clipboard,
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

const MOBILE_DYNAMIC_VARS: [(&str, &str); 5] = [
    ("日期", "{{date}}"),
    ("时间", "{{time}}"),
    ("日期时间", "{{datetime}}"),
    ("星期", "{{weekday}}"),
    ("剪贴板", "{{clipboard}}"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MobileTextPlan {
    /// 无需读取剪贴板，已得到最终处理结果。
    Ready(String),
    /// 命中包含 `{{clipboard}}` 的快捷短语，需在用户主动触发的异步任务中按需读取系统剪贴板。
    NeedsClipboard { template: String },
}

/// 规划移动端本地文本处理：仅在命中且模板确实包含 `{{clipboard}}` 时才请求异步剪贴板读取，
/// 其余快捷短语与本地规则均同步完成且不触碰剪贴板。
pub fn plan_mobile_text(
    prefs: &Preferences,
    raw: &str,
    now: LocalDateTimeParts,
    locale: crate::i18n::Locale,
) -> Result<MobileTextPlan, String> {
    if let Some(hit) = prefs.match_snippet(raw) {
        if template_uses_clipboard(&hit.snippet.content) {
            return Ok(MobileTextPlan::NeedsClipboard {
                template: hit.snippet.content.clone(),
            });
        }
        return render_content_checked(
            &hit.snippet.content,
            now,
            locale,
            ClipboardReadResult::Empty,
        )
        .map(MobileTextPlan::Ready);
    }
    prefs.process(raw).map(MobileTextPlan::Ready)
}

/// 带显式剪贴板状态的移动端文本处理管线：剪贴板为空或读取受限时明确报错，绝不静默清空 `{{clipboard}}`。
pub fn process_mobile_text_with_clipboard(
    prefs: &Preferences,
    raw: &str,
    now: LocalDateTimeParts,
    locale: crate::i18n::Locale,
    clipboard: ClipboardReadResult<'_>,
) -> Result<String, String> {
    match plan_mobile_text(prefs, raw, now, locale)? {
        MobileTextPlan::Ready(text) => Ok(text),
        MobileTextPlan::NeedsClipboard { template } => {
            render_content_checked(&template, now, locale, clipboard)
        }
    }
}

/// 移动端同步离线文本处理管线：复用全平台共享的快捷短语整句匹配（含数字 ITN 兜底）与升级版 `rule_table`。
/// 若命中含 `{{clipboard}}` 的模板，显式返回能力限制错误，防止同步调用把剪贴板占位符静默替换为空内容。
pub fn process_mobile_text(prefs: &Preferences, raw: &str) -> Result<String, String> {
    process_mobile_text_with_clipboard(
        prefs,
        raw,
        current_local_datetime(),
        crate::i18n::current(),
        ClipboardReadResult::Unavailable("请通过移动端按钮触发异步剪贴板读取"),
    )
}

/// 移动端新建或更新快捷短语，保持与桌面端一致的必填项、上限与重名触发词校验。
pub fn save_mobile_snippet(
    list: &mut Vec<Snippet>,
    editing_id: Option<&str>,
    raw_trigger: &str,
    raw_aliases: &str,
    raw_content: &str,
) -> Result<(), String> {
    let trigger: String = raw_trigger.trim().chars().take(MAX_TRIGGER_CHARS).collect();
    if trigger.is_empty() {
        return Err("请填写触发词".into());
    }
    if normalize_voice_core(&trigger).is_empty() {
        return Err("触发词需包含有效文字或字母数字".into());
    }
    if raw_content.trim().is_empty() {
        return Err("请填写展开内容".into());
    }
    if raw_content.chars().count() > MAX_CONTENT_CHARS {
        return Err(format!("单条快捷短语正文不能超过 {MAX_CONTENT_CHARS} 个字符"));
    }
    let aliases = split_aliases(raw_aliases, &trigger);
    if editing_id.is_none() && list.len() >= MAX_SNIPPETS {
        return Err(format!("最多支持 {MAX_SNIPPETS} 条快捷短语"));
    }

    let mut own_keys = std::collections::HashSet::new();
    for term in std::iter::once(trigger.as_str()).chain(aliases.iter().map(String::as_str)) {
        let key = normalize_voice_core(term);
        if !key.is_empty() {
            own_keys.insert(key);
        }
    }
    for other in list.iter() {
        if editing_id.is_some_and(|id| id == other.id) {
            continue;
        }
        for term in std::iter::once(other.trigger.as_str())
            .chain(other.aliases.iter().map(String::as_str))
        {
            let key = normalize_voice_core(term);
            if !key.is_empty() && own_keys.contains(&key) {
                return Err("触发词或别名与已有短语冲突".into());
            }
        }
    }

    if let Some(id) = editing_id {
        if let Some(item) = list.iter_mut().find(|v| v.id == id) {
            item.trigger = trigger;
            item.aliases = aliases;
            item.content = raw_content.to_owned();
            return Ok(());
        }
    }

    let mut next_num = list.len() + 1;
    let id = loop {
        let candidate = format!("mobile-snip-{next_num}");
        if list.iter().all(|v| v.id != candidate) {
            break candidate;
        }
        next_num += 1;
    };
    list.push(Snippet {
        id,
        enabled: true,
        trigger,
        aliases,
        shortcut_code: String::new(),
        content: raw_content.to_owned(),
    });
    Ok(())
}

fn next_locale_code(current: crate::i18n::Locale) -> &'static str {
    match current {
        crate::i18n::Locale::ZhHans => "zh-Hant",
        crate::i18n::Locale::ZhHant => "en",
        crate::i18n::Locale::En => "zh-Hans",
    }
}

fn locale_short_badge(current: crate::i18n::Locale) -> &'static str {
    match current {
        crate::i18n::Locale::ZhHans => "简",
        crate::i18n::Locale::ZhHant => "繁",
        crate::i18n::Locale::En => "EN",
    }
}

pub fn home(persist: bool, expanded: bool) -> AnyElement {
    home_with(persist, expanded, 0, Vec::new())
}

pub(crate) fn home_with(
    persist: bool,
    expanded: bool,
    initial_tab: usize,
    preview_snippets: Vec<Snippet>,
) -> AnyElement {
    let message = signal(String::new());
    let (prefs, _, _) = settings::preferences(persist, message);
    if !persist && !preview_snippets.is_empty() {
        prefs.update(|p| {
            p.snippets_enabled = true;
            p.snippets = preview_snippets;
        });
    }
    let input = signal(String::new());
    let output = signal(String::new());
    let apply_busy = signal(false);
    let apply_gen = Arc::new(AtomicU64::new(0));
    let panel_open = signal(expanded || initial_tab > 0);
    let panel_tab = signal(initial_tab.min(1));
    let bulk_draft = signal(prefs.with_untracked(|p| {
        if !p.substitutions.trim().is_empty() {
            p.substitutions.clone()
        } else {
            crate::rules::serialize(&p.rule_table, true)
        }
    }));
    let bulk_error = signal(String::new());

    // 移动端快捷短语行内编辑器状态
    let snip_editing = signal(None::<Option<String>>);
    let snip_trigger = signal(String::new());
    let snip_aliases = signal(String::new());
    let snip_content = signal(String::new());
    let snip_error = signal(String::new());
    let snip_confirm_del = signal(None::<String>);

    let locale = computed(move || {
        let pref = prefs.with(|p| p.ui_locale.clone());
        if !persist && pref == "system" {
            crate::i18n::current()
        } else {
            crate::i18n::resolve(&pref)
        }
    });

    let commit_bulk = move || {
        if !prefs.with_untracked(|p| p.rules) {
            bulk_error.set(String::new());
            return;
        }
        let draft = bulk_draft.get_untracked();
        let is_legacy = prefs.with_untracked(|p| !p.substitutions.trim().is_empty());
        if is_legacy {
            let mut candidate = prefs.get_untracked();
            candidate.substitutions = draft.clone();
            match candidate.text_rules() {
                Ok(_) => {
                    crate::rules::upgrade(&mut candidate);
                    let synced = crate::rules::serialize(&candidate.rule_table, true);
                    prefs.set(candidate);
                    bulk_draft.set(synced);
                    bulk_error.set(String::new());
                }
                Err(err) => {
                    prefs.update(|p| p.substitutions = draft);
                    bulk_error.set(err);
                }
            }
            return;
        }
        let current = prefs.with_untracked(|p| p.rule_table.clone());
        match crate::rules::edited(&draft, true, &current) {
            Ok(next_table) => {
                prefs.update(|p| {
                    p.rule_table = next_table;
                    p.substitutions.clear();
                });
                bulk_error.set(String::new());
            }
            Err(err) => bulk_error.set(err),
        }
    };

    let root_owner = nsh_core::element::Owner::current();

    dynamic(move || {
        let active_loc = locale.get();
        crate::i18n::set_active(active_loc);
        let t = theme();
        let gen_for_input = apply_gen.clone();
        let gen_for_apply = apply_gen.clone();
        view()
            .flex_col()
            .flex_1()
            .bg(rgb(t.bg))
            .p_safe_area()
            .font_family(FONT)
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .px(px(18.))
                    .h(px(56.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .gap(px(8.))
                    .child(icon(Page::Dictation, t.accent, 20.))
                    .child(heading("说吧！"))
                    .child(view().flex_1())
                    .child(
                        action("界面语言", move || {
                            let next = next_locale_code(crate::i18n::current());
                            prefs.update(|p| p.ui_locale = next.into());
                        })
                        .h(px(36.))
                        .min_w(px(38.))
                        .px(px(8.))
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(t.surface_bg())
                        .child(raw_line(locale_short_badge(active_loc), 12., t.muted)),
                    )
                    .child(dynamic(move || {
                        button(
                            if panel_open.get() {
                                "完成"
                            } else {
                                "本地规则"
                            },
                            false,
                            move || {
                                reveal();
                                if panel_open.get_untracked() {
                                    if prefs.with_untracked(|p| p.rules) {
                                        commit_bulk();
                                        if !bulk_error.with_untracked(String::is_empty) {
                                            return;
                                        }
                                    } else {
                                        bulk_error.set(String::new());
                                    }
                                    snip_editing.set(None);
                                    snip_confirm_del.set(None);
                                } else {
                                    bulk_draft.set(prefs.with_untracked(|p| {
                                        if !p.substitutions.trim().is_empty() {
                                            p.substitutions.clone()
                                        } else {
                                            crate::rules::serialize(&p.rule_table, true)
                                        }
                                    }));
                                    bulk_error.set(String::new());
                                }
                                panel_open.update(|v| *v = !*v);
                            },
                        )
                        .h(px(44.))
                    })),
            )
            .child(
                scroll().flex_1().child(
                    view()
                        .flex_col()
                        .gap(px(12.))
                        .p(px(18.))
                        .child(when(
                            move || panel_open.get(),
                            move || {
                                view()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(segments(
                                        &["本地规则", "快捷短语"],
                                        move || panel_tab.get(),
                                        move |i| {
                                            reveal();
                                            panel_tab.set(i);
                                        },
                                    ))
                                    .child(dynamic(move || {
                                        if panel_tab.get() == 0 {
                                            mobile_rules_section(
                                                prefs,
                                                bulk_draft,
                                                bulk_error,
                                                commit_bulk,
                                            )
                                        } else {
                                            mobile_snippets_section(
                                                prefs,
                                                snip_editing,
                                                snip_trigger,
                                                snip_aliases,
                                                snip_content,
                                                snip_error,
                                                snip_confirm_del,
                                            )
                                        }
                                    }))
                            },
                        ))
                        .child(line("原文", 14., t.muted))
                        .child(editor(
                            "原文",
                            "使用系统键盘听写，或粘贴文本",
                            188.,
                            move || input.get(),
                            move |v| {
                                gen_for_input.fetch_add(1, Ordering::AcqRel);
                                apply_busy.try_set(false);
                                input.set(v.into());
                            },
                        ))
                        .child(
                            button("应用本地规则", true, move || {
                                if panel_open.get_untracked() && prefs.with_untracked(|p| p.rules)
                                {
                                    commit_bulk();
                                    if !bulk_error.with_untracked(String::is_empty) {
                                        message.set(bulk_error.get_untracked());
                                        return;
                                    }
                                }
                                let req_id = gen_for_apply.fetch_add(1, Ordering::AcqRel) + 1;
                                let snapshot = prefs.get_untracked();
                                let raw = input.get_untracked();
                                let now = current_local_datetime();
                                match plan_mobile_text(&snapshot, &raw, now, active_loc) {
                                    Ok(MobileTextPlan::Ready(v)) => {
                                        apply_busy.set(false);
                                        output.set(v);
                                        message.set(String::new());
                                    }
                                    Ok(MobileTextPlan::NeedsClipboard { template }) => {
                                        if !persist {
                                            apply_busy.set(false);
                                            if let Err(err) = render_content_checked(
                                                &template,
                                                now,
                                                active_loc,
                                                ClipboardReadResult::Unavailable(
                                                    "预览模式未读取系统剪贴板",
                                                ),
                                            ) {
                                                message.set(err);
                                            }
                                            return;
                                        }
                                        apply_busy.set(true);
                                        message.set(String::new());
                                        let gen_async = gen_for_apply.clone();
                                        let _ = root_owner.run(|| {
                                            spawn(async move {
                                                // 先查是否有文本，避免剪贴板为空时在 iOS 上触发无意义的粘贴权限弹窗。
                                                let has_text =
                                                    nsh_core::element::clipboard_has_text().await;
                                                if gen_async.load(Ordering::Acquire) != req_id {
                                                    return;
                                                }
                                                let clip_text = if has_text {
                                                    nsh_core::element::clipboard_text().await
                                                } else {
                                                    String::new()
                                                };
                                                if gen_async.load(Ordering::Acquire) != req_id {
                                                    return;
                                                }
                                                let clip =
                                                    classify_nsh_clipboard_read(has_text, &clip_text);
                                                let res = render_content_checked(
                                                    &template,
                                                    current_local_datetime(),
                                                    active_loc,
                                                    clip,
                                                );
                                                let _ = apply_busy.try_set(false);
                                                match res {
                                                    Ok(v) => {
                                                        let _ = output.try_set(v);
                                                        let _ = message.try_set(String::new());
                                                    }
                                                    Err(err) => {
                                                        let _ = message.try_set(err);
                                                    }
                                                }
                                            })
                                        });
                                    }
                                    Err(e) => {
                                        apply_busy.set(false);
                                        message.set(e);
                                    }
                                }
                            })
                            .h(px(46.))
                            .disabled(move || {
                                apply_busy.get() || input.with(|v| v.trim().is_empty())
                            }),
                        )
                        .child(when(
                            move || !message.get().is_empty(),
                            move || {
                                text(move || crate::i18n::t(&message.get()).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(14.))
                                    .text_color(rgb(theme().err))
                            },
                        ))
                        .child(row(
                            "处理结果",
                            copy_button(move || output.get_untracked(), message)
                                .w(px(44.))
                                .h(px(44.))
                                .disabled(move || output.with(String::is_empty)),
                        ))
                        .child(editor(
                            "结果",
                            "处理后的文本会显示在这里",
                            180.,
                            move || output.get(),
                            move |v| output.set(v.into()),
                        )),
                ),
            )
    })
    .into_element()
}

fn mobile_rules_section(
    prefs: Signal<Preferences>,
    bulk_draft: Signal<String>,
    bulk_error: Signal<String>,
    commit_bulk: impl Fn() + Copy + 'static,
) -> View {
    view()
        .flex_col()
        .gap(px(8.))
        .child(toggle(
            "中文数字转写",
            move || prefs.with(|p| p.digits),
            move || prefs.update(|p| p.digits = !p.digits),
        ))
        .child(toggle(
            "本地规则替换",
            move || prefs.with(|p| p.rules),
            move || {
                prefs.update(|p| p.rules = !p.rules);
                if !prefs.with_untracked(|p| p.rules) {
                    bulk_error.set(String::new());
                }
            },
        ))
        .child(when(
            move || prefs.with(|p| p.rules),
            move || {
                let placeholder = move || {
                    if prefs.with(|p| !p.substitutions.trim().is_empty()) {
                        "旧版替换表格式有误，修正（查找 → 替换）后将自动升级".to_owned()
                    } else {
                        "每行一条：查找词 = 替换词（# 开头停用）".to_owned()
                    }
                };
                view()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        editor(
                            "本地规则",
                            placeholder,
                            138.,
                            move || bulk_draft.get(),
                            move |v| {
                                bulk_draft.set(v.into());
                                bulk_error.set(String::new());
                            },
                        )
                        .on_blur(commit_bulk),
                    )
                    .child(when(
                        move || !bulk_error.with(String::is_empty),
                        move || {
                            text(move || crate::i18n::t(&bulk_error.get()).into_owned())
                                .font_family(FONT)
                                .text_size(px(12.5))
                                .text_color(rgb(theme().err))
                        },
                    ))
            },
        ))
}

fn mobile_snippets_section(
    prefs: Signal<Preferences>,
    editing: Signal<Option<Option<String>>>,
    draft_trigger: Signal<String>,
    draft_aliases: Signal<String>,
    draft_content: Signal<String>,
    draft_error: Signal<String>,
    confirm_del: Signal<Option<String>>,
) -> View {
    let t = theme();
    view()
        .flex_col()
        .gap(px(10.))
        .child(toggle(
            "快捷短语整句展开",
            move || prefs.with(|p| p.snippets_enabled),
            move || prefs.update(|p| p.snippets_enabled = !p.snippets_enabled),
        ))
        .child(toggle(
            "拼音同音模糊匹配",
            move || prefs.with(|p| p.snippets_homophone_match),
            move || prefs.update(|p| p.snippets_homophone_match = !p.snippets_homophone_match),
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    text(move || {
                        let n = prefs.with(|p| p.snippets.len());
                        let raw = if n > 0 {
                            format!("短语列表（{n}）")
                        } else {
                            "短语列表".into()
                        };
                        crate::i18n::t(&raw).into_owned()
                    })
                    .font_family(FONT)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.muted)),
                )
                .child(
                    button("新建短语", true, move || {
                        draft_trigger.set(String::new());
                        draft_aliases.set(String::new());
                        draft_content.set(String::new());
                        draft_error.set(String::new());
                        confirm_del.set(None);
                        editing.set(Some(None));
                    })
                    .h(px(36.)),
                ),
        )
        .child(dynamic(move || {
            let Some(edit_target) = editing.get() else {
                return view();
            };
            let target_id = edit_target.clone();
            view()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.surface_bg())
                .child(
                    line(
                        if edit_target.is_some() {
                            "编辑短语"
                        } else {
                            "新建短语"
                        },
                        13.5,
                        t.fg,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(editor(
                    "触发词",
                    "例如：公司地址",
                    36.,
                    move || draft_trigger.get(),
                    move |v| {
                        draft_trigger.set(v.into());
                        draft_error.set(String::new());
                    },
                ))
                .child(editor(
                    "别名（逗号分隔）",
                    "别名（逗号分隔）",
                    36.,
                    move || draft_aliases.get(),
                    move |v| {
                        draft_aliases.set(v.into());
                        draft_error.set(String::new());
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(MOBILE_DYNAMIC_VARS.map(|(lbl, token)| {
                            action(&format!("插入 {lbl}"), move || {
                                draft_content.update(|v| v.push_str(token));
                                draft_error.set(String::new());
                            })
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.bg))
                            .child(raw_line(format!("+{}", crate::i18n::t(lbl)), 11.5, t.muted))
                        })),
                )
                .child(
                    line(
                        "{{clipboard}} 仅在点击「应用本地规则」并命中该短语时按需读取系统剪贴板；剪贴板为空或受系统权限限制时会保留原文并提示。",
                        11.5,
                        t.subtle,
                    )
                    .line_height(nsh_core::LineHeight::Multiple(1.45)),
                )
                .child(editor(
                    "展开内容",
                    "展开内容",
                    104.,
                    move || draft_content.get(),
                    move |v| {
                        draft_content.set(v.into());
                        draft_error.set(String::new());
                    },
                ))
                .child(when(
                    move || !draft_error.with(String::is_empty),
                    move || {
                        text(move || crate::i18n::t(&draft_error.get()).into_owned())
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(theme().err))
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            secondary("取消", move || {
                                editing.set(None);
                                draft_error.set(String::new());
                            })
                            .h(px(36.)),
                        )
                        .child(
                            button("保存", true, move || {
                                let mut next = prefs.with_untracked(|p| p.snippets.clone());
                                match save_mobile_snippet(
                                    &mut next,
                                    target_id.as_deref(),
                                    &draft_trigger.get_untracked(),
                                    &draft_aliases.get_untracked(),
                                    &draft_content.get_untracked(),
                                ) {
                                    Ok(()) => {
                                        prefs.update(|p| p.snippets = next);
                                        editing.set(None);
                                        draft_error.set(String::new());
                                    }
                                    Err(err) => draft_error.set(err),
                                }
                            })
                            .h(px(36.)),
                        ),
                )
        }))
        .child(dynamic(move || {
            let items = prefs.with(|p| p.snippets.clone());
            if items.is_empty() {
                return view()
                    .p(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .child(line(
                        "暂无快捷短语。输入或粘贴触发词后点击「应用本地规则」即可展开多行内容。",
                        12.5,
                        t.subtle,
                    ));
            }
            view()
                .flex_col()
                .gap(px(8.))
                .children(items.into_iter().map(move |item| {
                    let id_toggle = item.id.clone();
                    let id_edit = item.id.clone();
                    let id_del = item.id.clone();
                    let id_del_confirm = item.id.clone();
                    let id_del_check = item.id.clone();
                    let trigger_for_edit = item.trigger.clone();
                    let aliases_for_edit = item.aliases.join(", ");
                    let content_for_edit = item.content.clone();
                    let enabled = item.enabled;
                    let summary = summarize_content(&item.content);
                    view()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(t.surface_bg())
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            view()
                                                .flex_row()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    raw_line(
                                                        item.trigger.clone(),
                                                        13.5,
                                                        if enabled { t.fg } else { t.subtle },
                                                    )
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .truncate(),
                                                )
                                                .children(item.aliases.iter().take(2).map(|a| {
                                                    view()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .bg(rgb(t.bg))
                                                        .child(raw_line(a.clone(), 11., t.muted))
                                                })),
                                        )
                                        .child(raw_line(summary, 12., t.subtle).truncate()),
                                )
                                .child(switch(
                                    &format!("启用快捷短语 {}", item.trigger),
                                    move || enabled,
                                    move || {
                                        prefs.update(|p| {
                                            if let Some(s) =
                                                p.snippets.iter_mut().find(|v| v.id == id_toggle)
                                            {
                                                s.enabled = !s.enabled;
                                            }
                                        });
                                    },
                                )),
                        )
                        .child(dynamic(move || {
                            let is_confirming =
                                confirm_del.get().as_deref() == Some(id_del_check.as_str());
                            let id_e = id_edit.clone();
                            let t_e = trigger_for_edit.clone();
                            let a_e = aliases_for_edit.clone();
                            let c_e = content_for_edit.clone();
                            let id_d = id_del.clone();
                            let id_dc = id_del_confirm.clone();
                            if is_confirming {
                                view()
                                    .flex_row()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        secondary("取消", move || confirm_del.set(None)).h(px(32.)),
                                    )
                                    .child(
                                        action("确认删除", move || {
                                            prefs.update(|p| {
                                                p.snippets.retain(|v| v.id != id_dc);
                                            });
                                            if editing.get_untracked() == Some(Some(id_dc.clone()))
                                            {
                                                editing.set(None);
                                            }
                                            confirm_del.set(None);
                                        })
                                        .h(px(32.))
                                        .px(px(10.))
                                        .bg(rgb(blend(t.bg, t.err, 16)))
                                        .border_1()
                                        .border_color(rgb(blend(t.bg, t.err, 36)))
                                        .child(line("确认删除", 12., t.err)),
                                    )
                            } else {
                                view()
                                    .flex_row()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        secondary("编辑", move || {
                                            draft_trigger.set(t_e.clone());
                                            draft_aliases.set(a_e.clone());
                                            draft_content.set(c_e.clone());
                                            draft_error.set(String::new());
                                            confirm_del.set(None);
                                            editing.set(Some(Some(id_e.clone())));
                                        })
                                        .h(px(32.)),
                                    )
                                    .child(
                                        button("删除", false, move || {
                                            confirm_del.set(Some(id_d.clone()));
                                        })
                                        .h(px(32.)),
                                    )
                            }
                        }))
                }))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{Preferences, Snippet};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn mobile_pipeline_applies_rule_table_and_snippets_with_itn() {
        let mut p = Preferences {
            digits: true,
            rules: true,
            snippets_enabled: true,
            snippets_homophone_match: false,
            rule_table: crate::rules::CATALOG.defaults.clone(),
            ..Default::default()
        };
        p.rule_table = crate::rules::edited("说巴 = 说吧！", true, &p.rule_table).unwrap();
        assert_eq!(process_mobile_text(&p, "说巴不错").unwrap(), "说吧！不错");

        p.snippets.push(Snippet {
            id: "s1".into(),
            trigger: "账号123".into(),
            content: "hello@example.com".into(),
            enabled: true,
            ..Default::default()
        });
        assert_eq!(
            process_mobile_text(&p, "账号一二三").unwrap(),
            "hello@example.com"
        );
    }

    #[test]
    fn mobile_snippet_crud_validates_duplicates_and_updates_in_place() {
        let mut list = Vec::new();
        assert!(save_mobile_snippet(&mut list, None, "  ", "", "hi").is_err());
        assert!(save_mobile_snippet(&mut list, None, "公司地址", "", "  ").is_err());

        save_mobile_snippet(
            &mut list,
            None,
            "公司地址",
            "办公地址, 邮寄地址",
            "上海市示例路 88 号",
        )
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].aliases, vec!["办公地址", "邮寄地址"]);

        // 冲突别名应被拒绝
        assert!(
            save_mobile_snippet(&mut list, None, "邮寄地址", "", "其他内容").is_err()
        );

        // 原位编辑自身允许保留原触发词并更新正文
        let id = list[0].id.clone();
        save_mobile_snippet(
            &mut list,
            Some(&id),
            "公司地址",
            "办公地址",
            "上海市示例路 99 号",
        )
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].content, "上海市示例路 99 号");
        assert_eq!(list[0].aliases, vec!["办公地址"]);
    }

    #[test]
    fn mobile_clipboard_snippet_reads_only_on_hit_and_rejects_empty_or_denied_reads() {
        let now = LocalDateTimeParts {
            year: 2026,
            month: 12,
            day: 19,
            hour: 14,
            minute: 30,
            weekday: 6,
        };
        let mut p = Preferences {
            digits: true,
            rules: true,
            snippets_enabled: true,
            snippets_homophone_match: false,
            ..Default::default()
        };
        p.snippets.push(Snippet {
            id: "s-date".into(),
            trigger: "今日日期".into(),
            content: "{{date}} {{time}} {{weekday}}".into(),
            enabled: true,
            ..Default::default()
        });
        p.snippets.push(Snippet {
            id: "s-clip".into(),
            trigger: "粘贴备注".into(),
            content: "[{{date}}] {{clipboard}}".into(),
            enabled: true,
            ..Default::default()
        });

        // 1. 不含 {{clipboard}} 的短语与普通文本绝不请求剪贴板，且 {{weekday}} 跟随当前界面语言
        assert_eq!(
            plan_mobile_text(&p, "今日日期", now, crate::i18n::Locale::ZhHans).unwrap(),
            MobileTextPlan::Ready("2026-12-19 14:30 星期六".into())
        );
        assert_eq!(
            plan_mobile_text(&p, "今日日期", now, crate::i18n::Locale::En).unwrap(),
            MobileTextPlan::Ready("2026-12-19 14:30 Saturday".into())
        );
        assert_eq!(
            plan_mobile_text(&p, "普通句子", now, crate::i18n::Locale::ZhHans).unwrap(),
            MobileTextPlan::Ready("普通句子".into())
        );

        // 2. 命中含 {{clipboard}} 的短语才返回 NeedsClipboard 计划
        assert_eq!(
            plan_mobile_text(&p, "粘贴备注", now, crate::i18n::Locale::ZhHans).unwrap(),
            MobileTextPlan::NeedsClipboard {
                template: "[{{date}}] {{clipboard}}".into()
            }
        );

        // 3. 读取到真实文本时单次展开（不二次展开剪贴板中的变量）
        assert_eq!(
            process_mobile_text_with_clipboard(
                &p,
                "粘贴备注",
                now,
                crate::i18n::Locale::ZhHans,
                ClipboardReadResult::Text("来自剪贴板{{time}}"),
            )
            .unwrap(),
            "[2026-12-19] 来自剪贴板{{time}}"
        );

        // 4. 剪贴板为空、权限被拒或同步路径不得静默替换为空字符串
        assert!(
            process_mobile_text_with_clipboard(
                &p,
                "粘贴备注",
                now,
                crate::i18n::Locale::ZhHans,
                ClipboardReadResult::Empty,
            )
            .is_err()
        );
        assert!(
            process_mobile_text_with_clipboard(
                &p,
                "粘贴备注",
                now,
                crate::i18n::Locale::En,
                ClipboardReadResult::Unavailable("iOS paste permission refused"),
            )
            .is_err()
        );
        assert!(process_mobile_text(&p, "粘贴备注").is_err());
    }

    #[test]
    fn root_owner_spawn_survives_dynamic_child_disposal_and_handles_dead_signals() {
        static BUSY_RESET: AtomicBool = AtomicBool::new(false);
        static DEAD_TASK_FINISHED: AtomicBool = AtomicBool::new(false);
        BUSY_RESET.store(false, Ordering::Release);
        DEAD_TASK_FINISHED.store(false, Ordering::Release);

        #[component]
        fn MobileOwnerProbe() -> impl IntoElement {
            let root_owner = nsh_core::element::Owner::current();
            let apply_busy = signal(false);

            let (dynamic_child, _) = nsh_core::element::create_root(|| {
                apply_busy.set(true);
                let _ = root_owner.run(|| {
                    spawn(async move {
                        let _ = apply_busy.try_set(false);
                        BUSY_RESET.store(
                            apply_busy.try_get() == Some(false),
                            Ordering::Release,
                        );
                    })
                });
            });
            dynamic_child.dispose();

            let (dead_page, _) = nsh_core::element::create_root(|| {
                let dead_busy = signal(true);
                let _ = root_owner.run(|| {
                    spawn(async move {
                        let _ = dead_busy.try_set(false);
                        DEAD_TASK_FINISHED.store(true, Ordering::Release);
                    })
                });
            });
            dead_page.dispose();
            view()
        }

        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(400.), px(640.)));
        core.mount_root(&nsh_core::element::Root::new::<MobileOwnerProbe>(|| ()));
        core.commit().expect("mobile 根作用域测试");
        core.run_component_tasks();
        assert!(
            BUSY_RESET.load(Ordering::Acquire),
            "外层 dynamic 重建销毁子 Owner 时，挂在根 Owner 的任务应正常复位 apply_busy"
        );
        assert!(
            DEAD_TASK_FINISHED.load(Ordering::Acquire),
            "目标信号所属页面销毁后，try_set 回写不得 panic"
        );
    }
}
