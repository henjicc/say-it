//! 触屏入口不引用桌面窗口、全局按键、子进程或桌面音频运行库。
use super::*;

pub fn home(persist: bool) -> AnyElement {
    let message = signal(String::new());
    let prefs = settings::preferences(persist, message);
    let input = signal(String::new());
    let output = signal(String::new());
    let rules = signal(false);
    let t = theme();
    let copy = move || {
        let text = output.get_untracked();
        if text.is_empty() {
            return;
        }
        spawn(async move {
            if set_clipboard_text(text).await == ClipboardWrite::Failed {
                message.set("无法复制结果".into())
            }
        });
    };
    view()
        .flex_col()
        .flex_1()
        .bg(rgb(t.bg))
        .p_safe_area()
        .child(
            view()
                .flex_row()
                .items_center()
                .px(px(18.))
                .h(px(56.))
                .gap(px(8.))
                .child(icon(Page::Dictation, t.accent, 20.))
                .child(heading("说吧！"))
                .child(view().flex_1())
                .child(dynamic(move || {
                    button(
                        if rules.get() {
                            "完成"
                        } else {
                            "本地规则"
                        },
                        false,
                        move || rules.update(|v| *v = !*v),
                    )
                    .h(px(44.))
                })),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(18.))
                    .child(when(
                        move || rules.get(),
                        move || {
                            view()
                                .flex_col()
                                .gap(px(8.))
                                .child(toggle(
                                    "中文数字转写",
                                    move || prefs.with(|p| p.digits),
                                    move || prefs.update(|p| p.digits = !p.digits),
                                ))
                                .child(toggle(
                                    "查找与替换",
                                    move || prefs.with(|p| p.rules),
                                    move || prefs.update(|p| p.rules = !p.rules),
                                ))
                                .child(editor(
                                    "本地规则",
                                    "每行一条　查找 → 替换",
                                    138.,
                                    move || prefs.with(|p| p.substitutions.clone()),
                                    move |v| prefs.update(|p| p.substitutions = v.into()),
                                ))
                        },
                    ))
                    .child(line("原文", 14., t.muted))
                    .child(editor(
                        "原文",
                        "使用系统键盘听写，或粘贴文本",
                        188.,
                        move || input.get(),
                        move |v| input.set(v.into()),
                    ))
                    .child(
                        button("应用本地规则", true, move || {
                            match prefs.get_untracked().process(&input.get_untracked()) {
                                Ok(v) => {
                                    output.set(v);
                                    message.set(String::new())
                                }
                                Err(e) => message.set(e),
                            }
                        })
                        .h(px(46.)),
                    )
                    .child(when(
                        move || !message.get().is_empty(),
                        move || text(move || message.get()).text_color(rgb(RED)),
                    ))
                    .child(row("处理结果", button("复制", false, copy).h(px(44.))))
                    .child(editor(
                        "结果",
                        "",
                        180.,
                        move || output.get(),
                        move |v| output.set(v.into()),
                    )),
            ),
        )
        .into_element()
}
