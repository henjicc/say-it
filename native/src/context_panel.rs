use crate::{
    application::{ExecutionMode, Page, Preferences},
    context::Permission,
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

pub const NOTICE: (Page, usize) = (Page::Dictation, usize::MAX - 2);
pub const REDACTION: (Page, usize) = (Page::Dictation, usize::MAX - 3);

fn toggle(s: Studio) {
    if s.prefs.with_untracked(Preferences::context_enabled) {
        reveal();
        s.prefs.update(Preferences::clear_context_access);
    } else {
        s.modal.set(Some(NOTICE));
    }
}

fn reading_switch(s: Studio, label: &'static str) -> View {
    switch(
        label,
        move || s.prefs.with(Preferences::context_enabled),
        move || toggle(s),
    )
    .disabled(move || {
        s.mode_locked()
            || s.prefs.with(|p| {
                !p.polish
                    || ((p.execution == ExecutionMode::Cloud || p.dictation_route().is_some())
                        && p.dictation_service().is_none())
            })
    })
}

fn privacy_switch(s: Studio, label: &'static str) -> View {
    switch(
        label,
        move || s.prefs.with(|p| !p.allow_unredacted),
        move || {
            if s.prefs
                .with_untracked(|p| !p.allow_unredacted && p.dictation_service().is_some())
            {
                s.modal.set(Some(REDACTION));
            } else {
                s.prefs.update(|p| p.allow_unredacted = !p.allow_unredacted);
            }
        },
    )
    .disabled(move || s.mode_locked() || !s.prefs.with(|p| p.polish && p.context_enabled()))
}

pub fn guide(s: Studio, card: View) -> View {
    let t = theme();
    let enabled = move || s.prefs.with(Preferences::context_enabled);
    let example = move |masked: &'static str, visible: &'static str| {
        dynamic(move || {
            let private = s.prefs.with(|p| !p.allow_unredacted);
            let fg = if private { t.success } else { t.fg };
            view()
                .rounded(px(4.))
                .bg(rgb(blend(t.surface, fg, 12)))
                .px(px(6.))
                .py(px(2.))
                .child(line(if private { masked } else { visible }, 11., fg))
        })
    };
    card.gap(px(14.)).mb(px(15.)).child(
        view().flex_row().gap(px(16.)).child(view().flex_1().min_w(px(0.)).gap(px(4.))
            .child(view().flex_row().gap(px(8.)).items_center()
                .child(line("看屏识词",14.,t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(view().px(px(6.)).py(px(2.)).bg(rgb(t.line)).rounded(px(4.)).child(line("默认关闭",11.,t.muted))))
            .child(line("结合当前窗口中的文字识别专有名词与指代。截图仅在本机识别，本次运行有效，在线润色需要单独确认。",12.,t.muted)))
            .child(reading_switch(s,"看屏识词")))
        .child(when(enabled,move||slide(view().border_t_1().border_color(rgb(t.line)).pt(px(12.)).gap(px(10.))
            .child(view().flex_row().gap(px(16.)).items_center()
                .child(view().flex_1().min_w(px(0.)).child(line("屏幕隐私脱敏",13.,t.fg).font_weight(FontWeight::MEDIUM))
                    .child(line("自动遮蔽常见 API 密钥、手机号、证件号与银行卡号，脱敏可能有遗漏。",12.,t.subtle)))
                .child(privacy_switch(s,"屏幕隐私脱敏")))
            .child(view().flex_row().flex_wrap().gap(px(6.)).items_center().border_1().border_color(rgb(t.line)).rounded(px(6.)).bg(rgb(t.bg)).px(px(12.)).py(px(8.))
                .child(line("脱敏效果",11.,t.faint)).child(line("请把密钥",12.,t.muted))
                .child(example("[已脱敏密钥]","示例密钥")).child(line("发给",12.,t.muted)).child(example("138****0000","13800000000"))),
            -4.,true,180.)))
}

pub fn controls(s: Studio, pro: bool) -> View {
    if !cfg!(windows) {
        return view();
    }
    let name = if pro {
        "软件上下文"
    } else {
        "看屏识词"
    };
    let mask = if pro {
        "屏幕内容脱敏"
    } else {
        "屏幕隐私脱敏"
    };
    let enabled = move || s.prefs.with(Preferences::context_enabled);
    view().child(row(name,reading_switch(s,name))
        .tooltip(line("听写时在本机识别当前窗口文字，辅助识别专有名词。本次运行有效，使用在线润色时会单独确认。",12.,theme().fg)))
        .child(when(enabled,move||{
            let v=row(mask,privacy_switch(s,mask))
            .tooltip(line("自动遮蔽常见的 API 密钥、手机号、证件号与银行卡号。脱敏可能有遗漏。",12.,theme().fg));
            slide(v,-4.,true,180.)
        }))
        .child(dynamic(move||s.prefs.with(|p|{
            if p.context_enabled()&&p.dictation_service().is_some(){
                let label=if !p.wants_window_text(){
                    "当前设置下不会读取窗口文字。"
                }else if p.allow_unredacted{
                    "在线润色会发送当前窗口的原文，未开启脱敏。"
                }else{
                    "在线润色会发送当前窗口的文字，脱敏可能有遗漏。"
                };
                view().child(line(label,12.,theme().muted))
            }else{view()}
        })))
}

pub fn dialog(s: Studio, unmask: bool) -> View {
    let t = theme();
    let service = s.prefs.with_untracked(|p| p.dictation_service().cloned());
    let main = match &service {
        Some(model) if unmask => format!("关闭后，当前窗口中的文字会直接发送至 {}，其中可能包含密钥、手机号等敏感信息。", model.title()),
        Some(model) => format!("听写时会截取当前输入窗口，在本机识别文字并发送给 {} 润色。截图不会保存或上传。", model.title()),
        None => "听写时会截取当前输入窗口，在本机识别文字，帮助润色模型理解专有名词与指代。截图不会保存或上传。".to_owned(),
    };
    let sub = if unmask {
        "请确认窗口中没有敏感信息。"
    } else {
        "仅本次运行有效。自动跳过密码框和敏感软件，默认遮蔽常见敏感信息，仍可能有遗漏。"
    };
    view()
        .gap(px(14.))
        .child(line(main, 14., t.fg))
        .child(line(sub, 12., t.muted))
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(secondary("取消", move || s.modal.set(None)))
                .child(
                    button(
                        if unmask {
                            "确认关闭脱敏"
                        } else {
                            "确认开启"
                        },
                        true,
                        move || {
                            if !s.mode_locked()
                                && s.prefs.with_untracked(|p| {
                                    p.polish
                                        && p.dictation_service() == service.as_ref()
                                        && (service.is_some()
                                            || (p.execution != ExecutionMode::Cloud
                                                && p.dictation_route().is_none()))
                                        && (!unmask || (service.is_some() && p.context_enabled()))
                                })
                            {
                                reveal();
                                s.prefs.update(|p| {
                                    p.read_context = service
                                        .clone()
                                        .map_or(Permission::WindowLocal, Permission::Online);
                                    p.allow_unredacted = unmask;
                                });
                            } else {
                                s.message.set("模型已更换，请重新确认。".into());
                            }
                            s.modal.set(None)
                        },
                    )
                    .disabled(move || s.mode_locked()),
                ),
        )
}
