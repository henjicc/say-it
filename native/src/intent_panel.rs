use crate::{
    application::Preferences,
    application::{Layout, Page},
    picker::{Picker, dropdown},
    scenes,
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

pub const DIALOG: (Page, usize) = (Page::Dictation, usize::MAX - 4);

pub fn add(s: Studio, error: Signal<String>, name: &str) {
    s.prefs.update(|p| match p.intent_scope.ignore(name) {
        Err(e) => error.set(e.into()),
        Ok(()) => error.set(String::new()),
    });
}

fn option(
    s: Studio,
    name: &'static str,
    hint: &'static str,
    field: fn(&mut Preferences) -> &mut bool,
) -> View {
    crate::panels::pref(s, name, field)
        .min_h(px(44.))
        .tooltip(tip(hint))
}

fn ignored(s: Studio) -> View {
    let t = theme();
    let draft = signal(String::new());
    let error = signal(String::new());
    let apps = signal(Vec::new());
    let loading = signal(false);
    let refresh = move || {
        scenes::refresh_apps(s, loading, error, move |names| {
            let _ = apps.try_set(names);
        })
    };
    refresh();
    let commit = move || {
        add(s, error, &draft.get_untracked());
        if error.with_untracked(String::is_empty) {
            draft.set(String::new());
        }
    };
    let ignored = computed(move || s.prefs.with(|p| p.intent_scope.ignored.clone()));
    view()
        .child(group("忽略软件名单").pt(px(26.)).pb(px(12.)).tooltip(tip("在这些软件里使用语音输入时，跳过自动意图识别，只做听写与润色。")))
        .child(line("从运行中或本地软件添加", 12., t.muted))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .pt(px(6.))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .child(dropdown(s, Picker::Ignored(apps, error))),
                )
                .child(
                    tool(
                        if cfg!(target_os = "macos") {
                            "选择应用"
                        } else {
                            "选择程序"
                        },
                        scenes::FOLDER,
                        move || scenes::browse_app(s, error, move |name| add(s, error, name)),
                    )
                    .border_1()
                    .border_color(rgb(t.line))
                    .shadow_none(),
                )
                .child(
                    tool("刷新正在运行的软件", scenes::REFRESH, refresh)
                        .border_1()
                        .border_color(rgb(t.line))
                        .shadow_none()
                        .disabled(move || loading.get()),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .pt(px(12.))
                .pb(px(12.))
                .child(
                    view().flex_1().min_w(px(0.)).child(
                        editor(
                            "手动输入忽略软件名",
                            if cfg!(target_os = "macos") {
                                "也可输入进程名或应用名（如 Terminal 或 Safari）"
                            } else {
                                "也可输入进程名或应用名（如 WindowsTerminal.exe）"
                            },
                            28.,
                            move || draft.get(),
                            move |v| draft.set(v.into()),
                        )
                        .text_size(px(12.))
                        .py(px(2.))
                        .on_submit(move |_: &str| commit()),
                    ),
                )
                .child(
                    secondary("添加", commit).disabled(move || draft.with(|v| v.trim().is_empty())),
                ),
        )
        .child(when(
            move || !error.with(String::is_empty),
            move || dynamic(move || line(error.get(), 12., t.err)),
        ))
        .child(dynamic(move || {
            let names = ignored.get();
            if names.is_empty() {
                return view()
                    .py(px(4.))
                    .child(line("暂无忽略软件。", 12., t.subtle));
            }
            view().children(names.into_iter().map(move |app| {
                let label = format!("移除 {app}");
                view()
                    .flex_row()
                    .items_center()
                    .px(px(8.))
                    .min_h(px(34.))
                    .rounded(px(6.))
                    .hover(move |v| v.bg(t.hover_bg()))
                    .child(line(&app, 13., t.fg).flex_1().min_w(px(0.)).truncate())
                    .child(
                        tool(&label, CLOSE, move || {
                            s.prefs
                                .update(|p| p.intent_scope.ignored.retain(|name| name != &app));
                            error.set(String::new());
                        })
                        .w(px(26.))
                        .h(px(26.)),
                    )
            }))
        }))
}

pub fn dialog(s: Studio) -> View {
    let t = theme();
    let pro = s.layout.get_untracked() == Layout::Pro;
    let body = view()
        .p(px(20.))
        .child(group("允许自动触发").pt(px(2.)).pb(px(8.)).tooltip(tip("关闭某项后，语音输入快捷键不会自动触发它，仍可通过「助手」中的专属快捷键使用。")))
        .child(option(
            s,
            "选区改写",
            "选中文本后，按口述要求改写、精简、加标点或换语气。",
            |p| &mut p.intent_scope.edit,
        ))
        .child(option(
            s,
            "翻译",
            "翻译选中的句子或段落，或直接说“翻译成英文…”翻译口述内容。",
            |p| &mut p.intent_scope.translate,
        ))
        .child(option(
            s,
            "查词",
            "选中单词、缩写或短语时，在独立窗口显示词典释义。",
            |p| &mut p.intent_scope.define,
        ))
        .child(option(
            s,
            "智能助手",
            "默认关闭。开启后，提问或焦点不可输入时会自动转给智能助手；关闭后仅通过专属快捷键唤起。",
            |p| &mut p.intent_scope.ask,
        ))
        .when(pro, |v| v.child(ignored(s)));
    view()
        .flex_1()
        .min_h(px(0.))
        .child(scroll_fade(s.preview, body))
        .child(
            view()
                .flex_none()
                .flex_row()
                .justify_end()
                .border_t_1()
                .border_color(rgb(t.line))
                .px(px(20.))
                .py(px(12.))
                .child(
                    button("完成", true, move || s.modal.set(None))
                        .h(px(26.))
                        .px(px(9.)),
                ),
        )
}
