//! 触屏入口不引用桌面窗口、全局按键、子进程或桌面音频运行库。
use super::*;

pub fn home(persist: bool, expanded: bool) -> AnyElement {
    let message = signal(String::new());
    let (prefs, _) = settings::preferences(persist, message);
    let input = signal(String::new());
    let output = signal(String::new());
    let rules = signal(expanded);
    let t = theme();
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
                .child(dynamic(move || {
                    button(
                        if rules.get() {
                            "完成"
                        } else {
                            "本地规则"
                        },
                        false,
                        move || {
                            reveal();
                            rules.update(|v| *v = !*v)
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
                                .child(when(
                                    move || prefs.with(|p| p.rules),
                                    move || {
                                        editor(
                                            "本地规则",
                                            "每行一条　查找 → 替换",
                                            138.,
                                            move || prefs.with(|p| p.substitutions.clone()),
                                            move |v| prefs.update(|p| p.substitutions = v.into()),
                                        )
                                    },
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
                        .h(px(46.))
                        .disabled(move || input.with(|v| v.trim().is_empty())),
                    )
                    .child(when(
                        move || !message.get().is_empty(),
                        move || {
                            text(move || message.get())
                                .font_family(FONT)
                                .text_size(px(14.))
                                .text_color(rgb(RED))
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
        .into_element()
}
