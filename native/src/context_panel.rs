use crate::{
    application::{ExecutionMode, Page, Preferences},
    context::Permission,
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

pub const NOTICE: (Page, usize) = (Page::Dictation, usize::MAX - 2);

/// 统一的在线看屏/软件上下文隐私拦截弹窗待决动作（对齐 ui/src/features/models/OnlineScreenNoticeModal.tsx）。
#[derive(Clone, Debug, PartialEq)]
pub enum PendingScreenNotice {
    EnableDictationOnline,
    UsageDefaultModelSwitch {
        service_id: String,
        model_label: String,
        both: bool,
        vision_only: bool,
    },
    DictationModelSwitch {
        route_value: Option<String>,
        model_label: String,
    },
    AssistantVisionSwitch {
        route_key: String,
        route_value: String,
        model_label: String,
    },
    AssistantVisionToggle {
        model_label: String,
    },
    AssistantTextSwitch {
        route_key: String,
        route_value: String,
        model_label: String,
    },
    ProfileOnlineSwitch {
        profile_id: String,
        route_value: Option<String>,
        model_label: String,
        /// `Some(v)` 表示开启/切换方案的软件屏幕上下文目标值（保留 `None` = 跟随全局 / `Some(true)` = 开启）；
        /// `None` 表示切换方案的大模型路由。
        target_context: Option<Option<bool>>,
    },
}

pub fn request_online_switch_notice(s: Studio, pending: PendingScreenNotice) -> bool {
    if s.prefs
        .with_untracked(|p| p.context_online_notice_dismissed)
    {
        return false;
    }
    s.pending_screen_notice.set(Some(pending));
    s.modal.set(Some(NOTICE));
    true
}

fn toggle(s: Studio) {
    if s.prefs.with_untracked(Preferences::context_enabled) {
        reveal();
        s.prefs.update(Preferences::clear_context_access);
        return;
    }
    let online_svc = s.prefs.with_untracked(|p| p.dictation_service().cloned());
    match online_svc {
        None => {
            // 本地模型开启看屏识词不弹窗，直接生效（对齐 OnlineScreenNoticeModal.tsx）。
            reveal();
            s.prefs.update(|p| p.read_context = Permission::WindowLocal);
        }
        Some(svc) => {
            if s.prefs
                .with_untracked(|p| p.context_online_notice_dismissed)
            {
                reveal();
                s.prefs.update(|p| p.read_context = Permission::Online(svc));
            } else {
                s.pending_screen_notice
                    .set(Some(PendingScreenNotice::EnableDictationOnline));
                s.modal.set(Some(NOTICE));
            }
        }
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
                (p.execution == ExecutionMode::Cloud || p.dictation_route().is_some())
                    && p.dictation_service().is_none()
            })
    })
}

fn privacy_switch(s: Studio, label: &'static str) -> View {
    // 关闭脱敏直接切换，不再弹出多余二次确认框（对齐 React）。
    switch(
        label,
        move || s.prefs.with(|p| !p.allow_unredacted),
        move || {
            s.prefs.update(|p| p.allow_unredacted = !p.allow_unredacted);
        },
    )
    .disabled(move || s.mode_locked() || !s.prefs.with(Preferences::context_enabled))
}

pub fn guide_draft(
    card: View,
    draft_context: Signal<bool>,
    draft_redact: Signal<bool>,
    local_polish: impl Fn() -> bool + Copy + 'static,
) -> View {
    let t = theme();
    let example = move |masked: &'static str, visible: &'static str| {
        dynamic(move || {
            let private = draft_redact.get();
            let fg = if private { t.success } else { t.warn };
            view()
                .rounded(px(4.))
                .bg(rgb(blend(t.surface, fg, 14)))
                .px(px(6.))
                .py(px(2.))
                .child(
                    text(crate::i18n::t(if private { masked } else { visible }).into_owned())
                        .font_family(MONO_FONT)
                        .text_size(px(11.))
                        .text_color(rgb(fg)),
                )
        })
    };
    card.gap(px(14.)).mb(px(15.)).child(
        view().flex_row().gap(px(16.)).child(view().flex_1().min_w(px(0.)).gap(px(4.))
            .child(view().flex_row().gap(px(8.)).items_center()
                .child(line("看屏识词",14.,t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(dynamic(move || {
                    let is_local = local_polish();
                    if is_local {
                        view()
                            .px(px(6.))
                            .py(px(2.))
                            .bg(rgb(t.soft))
                            .rounded(px(4.))
                            .child(line("已为你默认开启", 11., t.accent))
                    } else {
                        view()
                            .px(px(6.))
                            .py(px(2.))
                            .bg(rgb(t.line))
                            .rounded(px(4.))
                            .child(line("默认关闭", 11., t.muted))
                    }
                })))
            .child(dynamic(move || {
                let desc = if local_polish() {
                    "结合当前窗口文字识别专有名词与指代，当前使用本地模型，所有文字仅在本机处理。"
                } else {
                    "结合当前窗口文字识别专有名词与指代；截图仅在本机 OCR，使用在线润色时会把识别出的窗口文字发给在线模型。"
                };
                line(desc, 12., t.muted)
            })))
            .child(switch(
                "看屏识词",
                move || draft_context.get(),
                move || {
                    reveal();
                    draft_context.update(|v| *v = !*v);
                },
            )))
        .child(when(move || draft_context.get(), move || slide(view().border_t_1().border_color(rgb(t.line)).pt(px(12.)).gap(px(10.))
            .child(view().flex_row().gap(px(16.)).items_center()
                .child(view().flex_1().min_w(px(0.)).child(line("屏幕隐私脱敏",13.,t.fg).font_weight(FontWeight::MEDIUM))
                    .child(line("自动遮蔽常见 API 密钥、手机号、证件号与银行卡号，脱敏可能有遗漏。",12.,t.subtle)))
                .child(switch(
                    "屏幕隐私脱敏",
                    move || draft_redact.get(),
                    move || draft_redact.update(|v| *v = !*v),
                )))
            .child(view().flex_row().flex_wrap().gap(px(6.)).items_center().border_1().border_color(rgb(t.line)).rounded(px(6.)).bg(t.canvas_bg()).px(px(12.)).py(px(8.))
                .child(line("脱敏效果",11.,t.faint)).child(line("请把密钥",12.,t.muted))
                .child(example("[已脱敏密钥]","sk-demo-0000xxxx")).child(line("发给",12.,t.muted)).child(example("138****0000","13800001234"))),
            -4.,true,180.)))
}

pub fn controls(s: Studio, pro: bool) -> View {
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
        .tooltip(tip("听写时在本机识别当前窗口文字，辅助识别专有名词。使用在线润色时会单独提醒。")))
        .child(when(enabled,move||{
            let v=row(mask,privacy_switch(s,mask))
            .tooltip(tip("自动遮蔽常见的 API 密钥、手机号、证件号与银行卡号。脱敏可能有遗漏。"));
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

pub fn dialog_title(s: Studio) -> &'static str {
    match s.pending_screen_notice.get_untracked() {
        Some(PendingScreenNotice::UsageDefaultModelSwitch { both: true, .. }) => {
            "默认大模型将使用屏幕内容"
        }
        Some(PendingScreenNotice::UsageDefaultModelSwitch {
            vision_only: true, ..
        })
        | Some(PendingScreenNotice::AssistantVisionSwitch { .. }) => "提问时将附带窗口截图",
        Some(PendingScreenNotice::AssistantVisionToggle { .. }) => "开启提问时看屏截图",
        Some(PendingScreenNotice::AssistantTextSwitch { .. }) => "提问时将附带窗口文字",
        Some(
            PendingScreenNotice::UsageDefaultModelSwitch { .. }
            | PendingScreenNotice::DictationModelSwitch { .. }
            | PendingScreenNotice::ProfileOnlineSwitch {
                target_context: None,
                ..
            },
        ) => "使用在线模型时的屏幕文字说明",
        _ => {
            if s.layout.get_untracked() == crate::application::Layout::Pro {
                "开启软件上下文"
            } else {
                "开启看屏识词"
            }
        }
    }
}

pub fn dialog(s: Studio) -> View {
    let t = theme();
    let dont_remind = signal(false);
    let pending = s
        .pending_screen_notice
        .get_untracked()
        .unwrap_or(PendingScreenNotice::EnableDictationOnline);
    let close = move || {
        s.pending_screen_notice.set(None);
        s.modal.set(None);
    };
    let is_switch = !matches!(
        pending,
        PendingScreenNotice::EnableDictationOnline
            | PendingScreenNotice::AssistantVisionToggle { .. }
            | PendingScreenNotice::ProfileOnlineSwitch {
                target_context: Some(_),
                ..
            }
    );
    let model_name = match &pending {
        PendingScreenNotice::EnableDictationOnline => s
            .prefs
            .with_untracked(|p| p.dictation_service().map(|m| m.title()))
            .unwrap_or_else(|| "在线大模型".into()),
        PendingScreenNotice::UsageDefaultModelSwitch { model_label, .. }
        | PendingScreenNotice::DictationModelSwitch { model_label, .. }
        | PendingScreenNotice::AssistantVisionSwitch { model_label, .. }
        | PendingScreenNotice::AssistantVisionToggle { model_label }
        | PendingScreenNotice::AssistantTextSwitch { model_label, .. }
        | PendingScreenNotice::ProfileOnlineSwitch { model_label, .. } => model_label.clone(),
    };
    let ctx_name = if s.layout.get_untracked() == crate::application::Layout::Pro {
        "软件上下文"
    } else {
        "看屏识词"
    };
    let (main_tpl, sub, disable_label): (&'static str, &'static str, &'static str) = match &pending {
        PendingScreenNotice::EnableDictationOnline
        | PendingScreenNotice::ProfileOnlineSwitch {
            target_context: Some(_),
            ..
        } => (
            "当前使用的是在线模型 {model}。开启后，听写时的窗口文字会随请求发送，让专有名词和指代更准确。",
            "本机已自动跳过密码框与黑名单软件，并默认对常见敏感信息脱敏，可随时关闭。",
            "",
        ),
        PendingScreenNotice::UsageDefaultModelSwitch { both: true, .. } => (
            "当前听写「看屏识词」与智能助手「看屏截图」均跟随默认大模型。切换为 {model} 后，听写时的窗口文字与提问时的窗口截图会随请求发送。",
            "本机已自动跳过密码框与黑名单软件，并默认对文字脱敏；也可直接切换并关闭两项看屏开关。",
            "切换并关闭看屏",
        ),
        PendingScreenNotice::UsageDefaultModelSwitch {
            vision_only: true, ..
        }
        | PendingScreenNotice::AssistantVisionSwitch { .. } => (
            "当前已开启「提问时允许看屏截图」。切换为支持视觉的 {model} 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
            "本机已自动跳过密码框与黑名单软件；如不希望发送截图，可选择下方「切换并关闭」。",
            "切换并关闭截图",
        ),
        PendingScreenNotice::AssistantVisionToggle { .. } => (
            "当前智能助手使用的是支持视觉的在线模型 {model}。开启后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
            "本机已自动跳过密码框与黑名单软件，可随时关闭。",
            "",
        ),
        PendingScreenNotice::AssistantTextSwitch { .. } => (
            "当前已开启「{ctxName}」。切换为 {model} 后，智能助手提问时会发送当前窗口文字帮助理解上下文。",
            "本机已自动跳过密码框与黑名单软件，并默认脱敏；选择「切换并关闭看屏」将同时关闭全局看屏识词。",
            "切换并关闭看屏",
        ),
        _ => (
            "当前已开启「{ctxName}」。切换为 {model} 后，听写时的窗口文字会随请求一并发送，以提升专有名词识别准确度。",
            "本机已自动跳过密码框与黑名单软件，并默认对常见敏感信息脱敏。",
            "切换并关闭看屏",
        ),
    };
    let ctx_display = crate::i18n::t(ctx_name).into_owned();
    let translated_main = crate::i18n::t(main_tpl).replace("{ctxName}", &ctx_display);
    let model_display = crate::i18n::t(&model_name).into_owned();
    let main_para = if let Some((before, after)) = translated_main.split_once("{model}") {
        text("")
            .font_family(FONT)
            .text_size(px(13.5))
            .text_color(rgb(t.fg))
            .line_height(nsh_core::LineHeight::Multiple(1.6))
            .child(text(before.to_owned()))
            .child(text(model_display).font_weight(FontWeight::SEMIBOLD))
            .child(text(after.to_owned()))
    } else {
        text(translated_main)
            .font_family(FONT)
            .text_size(px(13.5))
            .text_color(rgb(t.fg))
            .line_height(nsh_core::LineHeight::Multiple(1.6))
    };

    let pending_disable = pending.clone();
    let pending_confirm = pending;
    view()
        .child(
            view()
                .px(px(20.))
                .py(px(16.))
                .gap(px(10.))
                .child(main_para)
                .child(
                    line(sub, 12., t.subtle)
                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            checkbox(
                                "不再提醒",
                                move || dont_remind.get(),
                                move || dont_remind.update(|v| *v = !*v),
                            )
                            .ml(px(-9.)),
                        )
                        .child(
                            view()
                                .cursor_pointer()
                                .on_press(move || dont_remind.update(|v| *v = !*v))
                                .child(line("不再提醒", 12., t.subtle)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(if is_switch {
                            button("取消", false, close).h(px(26.))
                        } else {
                            secondary("取消", close).h(px(26.))
                        })
                        .when(is_switch, |v| {
                            let target = pending_disable.clone();
                            v.child(
                                secondary(disable_label, move || {
                                    if s.mode_locked() {
                                        return;
                                    }
                                    let remember = dont_remind.get_untracked();
                                    apply_screen_notice_choice(s, target.clone(), false, remember);
                                    close();
                                })
                                .disabled(move || s.mode_locked())
                                .h(px(26.)),
                            )
                        })
                        .child(
                            cancel_primary_button(
                                if is_switch { "确认切换" } else { "确认开启" },
                                !s.preview,
                                move || {
                                    if s.mode_locked() {
                                        return;
                                    }
                                    let remember = dont_remind.get_untracked();
                                    apply_screen_notice_choice(
                                        s,
                                        pending_confirm.clone(),
                                        true,
                                        remember,
                                    );
                                    close();
                                },
                            )
                            .disabled(move || s.mode_locked())
                            .h(px(26.)),
                        ),
                ),
        )
}

fn apply_screen_notice_choice(
    s: Studio,
    pending: PendingScreenNotice,
    keep_screen_context: bool,
    remember: bool,
) {
    if s.mode_locked() {
        return;
    }
    reveal();
    match pending {
        PendingScreenNotice::EnableDictationOnline => {
            s.prefs.update(|p| {
                if remember {
                    p.context_online_notice_dismissed = true;
                }
                if let Some(svc) = p.dictation_service().cloned() {
                    p.read_context = Permission::Online(svc);
                }
            });
        }
        PendingScreenNotice::UsageDefaultModelSwitch {
            service_id,
            both,
            vision_only,
            ..
        } => {
            s.update_models(|p| {
                let had_context = p.context_enabled();
                let had_vision = p.assistant.screen_vision_enabled;
                if remember {
                    if !vision_only {
                        p.context_online_notice_dismissed = true;
                    }
                    if both || vision_only {
                        p.assistant.screen_vision_notice_dismissed = true;
                    }
                }
                p.selection.routes.insert(
                    crate::picker::Picker::DefaultModel.title().into(),
                    service_id,
                );
                if keep_screen_context {
                    if !vision_only
                        && had_context
                        && let Some(svc) = p.dictation_service().cloned()
                    {
                        p.read_context = Permission::Online(svc);
                    }
                    if (both || vision_only)
                        && had_vision
                        && let Some(ask_svc) = p.service(crate::engine::Task::Ask).cloned()
                        && p.ask_capabilities_for(&ask_svc).vision
                    {
                        p.grant_vision_consent(&ask_svc, true);
                        p.assistant.screen_vision_enabled = true;
                    }
                } else {
                    if !vision_only
                        && p.selection
                            .routes
                            .get(crate::services::DICTATION_POLISH)
                            .map(String::as_str)
                            == Some(crate::services::FOLLOW)
                    {
                        p.clear_context_access();
                    }
                    if both || vision_only {
                        p.assistant.screen_vision_enabled = false;
                        p.session_vision_consent = None;
                    }
                }
            });
        }
        PendingScreenNotice::AssistantVisionSwitch {
            route_key,
            route_value,
            ..
        } => {
            s.update_models(|p| {
                if remember {
                    p.assistant.screen_vision_notice_dismissed = true;
                }
                p.selection.routes.insert(route_key, route_value);
                if keep_screen_context {
                    if let Some(ask_svc) = p.service(crate::engine::Task::Ask).cloned() {
                        p.grant_vision_consent(&ask_svc, true);
                        p.assistant.screen_vision_enabled = true;
                    }
                } else {
                    p.assistant.screen_vision_enabled = false;
                    p.session_vision_consent = None;
                }
            });
        }
        PendingScreenNotice::AssistantVisionToggle { .. } => {
            s.prefs.update(|p| {
                if remember {
                    p.assistant.screen_vision_notice_dismissed = true;
                }
                if let Some(ask_svc) = p.service(crate::engine::Task::Ask).cloned() {
                    p.grant_vision_consent(&ask_svc, true);
                    p.assistant.screen_vision_enabled = true;
                }
            });
        }
        PendingScreenNotice::DictationModelSwitch { route_value, .. } => {
            s.update_models(|p| {
                let had_context = p.context_enabled();
                if remember {
                    p.context_online_notice_dismissed = true;
                }
                match route_value {
                    Some(v) => {
                        p.selection
                            .routes
                            .insert(crate::services::DICTATION_POLISH.into(), v);
                    }
                    None => {
                        p.selection.routes.remove(crate::services::DICTATION_POLISH);
                    }
                }
                if keep_screen_context {
                    if had_context
                        && let Some(svc) = p.dictation_service().cloned()
                    {
                        p.read_context = Permission::Online(svc);
                    }
                } else {
                    p.clear_context_access();
                }
            });
        }
        PendingScreenNotice::AssistantTextSwitch {
            route_key,
            route_value,
            ..
        } => {
            s.update_models(|p| {
                if remember {
                    p.context_online_notice_dismissed = true;
                }
                p.selection.routes.insert(route_key, route_value);
                if keep_screen_context {
                    if let Some(svc) = p.service(crate::engine::Task::Ask).cloned() {
                        p.grant_ask_text_consent(&svc);
                    }
                } else {
                    p.clear_context_access();
                }
            });
        }
        PendingScreenNotice::ProfileOnlineSwitch {
            profile_id,
            route_value,
            target_context,
            ..
        } => {
            s.prefs.update(|p| {
                if remember {
                    p.context_online_notice_dismissed = true;
                }
                let target_service_id = route_value
                    .as_deref()
                    .and_then(|r| {
                        p.services
                            .iter()
                            .find(|svc| svc.id == r)
                            .map(|svc| svc.id.clone())
                    })
                    .or_else(|| {
                        route_value
                            .is_none()
                            .then(|| p.dictation_service().map(|svc| svc.id.clone()))
                            .flatten()
                    });
                if let Some(prof) = p.profiles.iter_mut().find(|pr| pr.id == profile_id) {
                    if let Some(next_ctx) = target_context {
                        if keep_screen_context {
                            prof.screen_context = next_ctx;
                            prof.screen_context_approved_service = if next_ctx == Some(true)
                                || (next_ctx.is_none() && prof.llm_route.is_some())
                            {
                                target_service_id
                            } else {
                                None
                            };
                        }
                    } else {
                        prof.llm_route = route_value;
                        if keep_screen_context {
                            prof.screen_context_approved_service =
                                if prof.screen_context == Some(true)
                                    || (prof.screen_context.is_none() && prof.llm_route.is_some())
                                {
                                    target_service_id
                                } else {
                                    None
                                };
                        } else {
                            prof.screen_context = Some(false);
                            prof.screen_context_approved_service = None;
                        }
                    }
                }
            });
        }
    }
}
