//! 规则化「听写方案」管理面板（1:1 对齐 `DictationProfilesPanel.tsx`）。
//!
//! 生效顺序：专属快捷键 > 前台软件匹配（自上而下）> 全局默认；方案内未覆写的项自动跟随全局设置。

use super::*;
use crate::application::{
    ExecutionMode, MAX_DICTATION_PROFILES, MAX_DICTATION_SHORTCUT_PROFILES,
    MAX_PROFILE_CONTEXT_NOTE_CHARS, MAX_PROFILE_MATCHERS, Polish, Preferences, Profile,
    ProfileProcessingMode, Recognition, SpeechModel,
};
use nsh_core::overlay::{Align, Placement};

pub const DELETE_DIALOG: (Page, usize) = (Page::Dictation, 9);

const CHEVRON_UP: &str = "M18 15l-6-6-6 6";
const CHEVRON_DOWN: &str = "M6 9l6 6 6-6";
const CHEVRON_RIGHT: &str = "M9 6l6 6-6 6";
const TRASH: &str = "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7";

#[derive(Clone, Copy)]
struct PresetSpec {
    title: &'static str,
    desc: &'static str,
    build: fn(Studio) -> Profile,
}

fn build_private_chat_preset(s: Studio) -> Profile {
    let installed = s.installed.get_untracked();
    let p = s.prefs.get_untracked();
    let asr = [
        SpeechModel::FunAsr,
        SpeechModel::SenseVoice,
        SpeechModel::Paraformer,
        SpeechModel::Qwen06,
        SpeechModel::Qwen17,
        SpeechModel::CohereNano,
        SpeechModel::Cohere,
    ]
    .into_iter()
    .find(|m| {
        let pack = crate::packs::Pack::Speech(*m);
        pack.mode(&p) != crate::application::LocalModelMode::Off
            && pack.status(installed) == crate::engine::Model::Current
    });
    let polish = [Polish::Balanced, Polish::Light, Polish::Large]
        .into_iter()
        .find(|m| {
            let pack = crate::packs::Pack::Text(*m);
            pack.mode(&p) != crate::application::LocalModelMode::Off
                && pack.status(installed) == crate::engine::Model::Current
        });
    let mut prof = Profile::preset_private_chat_with(asr, polish);
    if prof.asr_model.is_none()
        && let Some(extra) = crate::packs::installed_extra_packs()
            .into_iter()
            .find(|e| {
                e.kind() == crate::packs::ExtraPackKind::Asr
                    && e.mode(&p) != crate::application::LocalModelMode::Off
            })
    {
        prof.asr_model = Some(extra.manifest.id);
    }
    if prof.llm_route.is_none()
        && let Some(extra) = crate::packs::installed_extra_packs()
            .into_iter()
            .find(|e| {
                e.kind() == crate::packs::ExtraPackKind::Polish
                    && e.mode(&p) != crate::application::LocalModelMode::Off
            })
    {
        prof.llm_route = Some(extra.manifest.id);
    }
    prof
}

const PRESETS: [PresetSpec; 3] = [
    PresetSpec {
        title: "原文直出",
        desc: "纯语音识别、不润色、关读屏",
        build: |_| Profile::preset_raw(),
    },
    PresetSpec {
        title: "私密聊天",
        desc: "微信 / QQ 本地离线、关读屏",
        build: build_private_chat_preset,
    },
    PresetSpec {
        title: "正式文档",
        desc: "文档软件自动生效、读屏脱敏",
        build: |_| Profile::preset_formal_writing(),
    },
];

fn pending_online_notice_for_new_profile(
    p: &Preferences,
    profile: &Profile,
) -> Option<crate::context_panel::PendingScreenNotice> {
    if profile.screen_context != Some(true)
        || matches!(p.read_context, crate::context::Permission::Online(_))
        || p.context_online_notice_dismissed
    {
        return None;
    }
    let online_label = match profile.llm_route.as_deref() {
        Some(r) if is_local_polish_route(r) => None,
        Some(r) => p.services.iter().find(|svc| svc.id == r).map(|svc| svc.title()),
        None => p.dictation_service().map(|svc| svc.title()),
    }?;
    Some(crate::context_panel::PendingScreenNotice::ProfileOnlineSwitch {
        profile_id: profile.id.clone(),
        route_value: profile.llm_route.clone(),
        model_label: online_label,
        target_context: Some(Some(true)),
    })
}

fn add_profile(s: Studio, mut profile: Profile, editing: Option<Signal<Option<String>>>) {
    let mut created_id = None;
    let mut pending_notice = None;
    s.prefs.update(|p| {
        if p.profiles.len() >= MAX_DICTATION_PROFILES {
            s.message
                .set(format!("最多支持创建 {MAX_DICTATION_PROFILES} 条听写方案"));
            return;
        }
        if profile.id.trim().is_empty() {
            profile.id = uuid::Uuid::new_v4().to_string();
        }
        if profile.name.trim().is_empty() {
            profile.name = format!("听写方案 {}", p.profiles.len() + 1);
        }
        if !s.preview
            && let Some(notice) = pending_online_notice_for_new_profile(p, &profile)
        {
            // 未获全局在线读屏授权前先暂缓开启读屏，由统一隐私弹窗确认后再写入 `Some(true)`。
            profile.screen_context = None;
            pending_notice = Some(notice);
        }
        created_id = Some(profile.id.clone());
        p.profiles.push(profile);
        p.upgrade_profiles();
    });
    if let (Some(id), Some(ed)) = (created_id, editing) {
        ed.set(Some(id));
    }
    if let Some(notice) = pending_notice {
        crate::context_panel::request_online_switch_notice(s, notice);
    }
}

fn update_profile(s: Studio, id: &str, f: impl FnOnce(&mut Profile)) {
    s.prefs.update(|p| {
        if let Some(item) = p.profiles.iter_mut().find(|v| v.id == id) {
            f(item);
            p.upgrade_profiles();
        }
    });
}

fn move_profile(s: Studio, id: &str, delta: isize) {
    s.prefs.update(|p| {
        let Some(idx) = p.profiles.iter().position(|v| v.id == id) else {
            return;
        };
        let next = idx as isize + delta;
        if next < 0 || next as usize >= p.profiles.len() {
            return;
        }
        let item = p.profiles.remove(idx);
        p.profiles.insert(next as usize, item);
    });
}

fn model_override_count(p: &Profile) -> usize {
    usize::from(p.asr_model.is_some())
        + usize::from(p.llm_route.is_some())
        + usize::from(p.screen_context.is_some())
        + usize::from(p.screen_context != Some(false) && p.redaction.is_some())
        + usize::from(p.context_note.as_deref().is_some_and(|s| !s.trim().is_empty()))
}

fn output_override_count(p: &Profile) -> usize {
    let skipped = p.processing_mode.skips_smart();
    usize::from(p.processing_mode != ProfileProcessingMode::Inherit)
        + if skipped {
            0
        } else {
            usize::from(p.polish_level.is_some())
                + usize::from(p.smart_template_id.is_some())
                + usize::from(p.polish_min_chars.is_some())
                + usize::from(p.auto_intent.is_some())
        }
        + usize::from(p.inject_paste.is_some())
}

fn is_local_polish_route(route: &str) -> bool {
    Polish::from_key(route).is_some()
        || crate::packs::find_installed_extra_pack(route)
            .is_some_and(|e| e.kind() == crate::packs::ExtraPackKind::Polish)
}

fn asr_label(p: &Preferences, installed: engine::Models, key: Option<&str>) -> String {
    let Some(raw) = key.filter(|s| !s.trim().is_empty()) else {
        return "跟随全局识别模型".into();
    };
    if let Some(local) = SpeechModel::from_key(raw) {
        let pack = crate::packs::Pack::Speech(local);
        let available = p.execution != ExecutionMode::Cloud
            && pack.status(installed) == crate::engine::Model::Current
            && pack.mode(p) != crate::application::LocalModelMode::Off;
        let title = local.title(Recognition::Dictation);
        return if available {
            title.into()
        } else {
            format!("{title}（不可用）")
        };
    }
    if let Some(extra) = crate::packs::find_installed_extra_pack(raw)
        && extra.kind() == crate::packs::ExtraPackKind::Asr
    {
        let available = p.execution != ExecutionMode::Cloud
            && extra.mode(p) != crate::application::LocalModelMode::Off
            && extra.supports_scene(Recognition::Dictation);
        let name = extra.display_name();
        return if available {
            name
        } else {
            format!("{name}（不可用）")
        };
    }
    if let Some(m) = engine::cloud::models().find(|m| m.id == raw) {
        let available = if engine::cloud::is_apple_speech_id(&m.id) {
            p.execution != ExecutionMode::Cloud && p.offers_asr(m, Recognition::Dictation)
        } else {
            p.execution != ExecutionMode::Local && p.offers_asr(m, Recognition::Dictation)
        };
        return if available {
            m.label.clone()
        } else {
            format!("{}（不可用）", m.label)
        };
    }
    if let Some(c) = p
        .custom_asr_choices(Recognition::Dictation)
        .into_iter()
        .find(|c| c.id == raw)
    {
        return c.label;
    }
    if let Some(rest) = raw.strip_prefix("custom-asr:")
        && let Some((cp_id, model_id)) = rest.split_once(':')
        && let Some(cp) = p.custom_providers.iter().find(|c| c.id == cp_id)
        && let Some(m) = engine::cloud::models().find(|m| m.id == model_id)
    {
        return format!("{} · {}（不可用）", m.label, cp.display_name);
    }
    if let Some(ext) = p.plugin_choices(Some(Recognition::Dictation)).find(|c| c.id == raw) {
        return ext.label;
    }
    format!("{raw}（不可用）")
}

fn llm_label(p: &Preferences, installed: engine::Models, key: Option<&str>) -> String {
    let Some(raw) = key.filter(|s| !s.trim().is_empty()) else {
        return "跟随全局智能模型".into();
    };
    if let Some(local) = Polish::from_key(raw) {
        let pack = crate::packs::Pack::Text(local);
        let available = p.execution != ExecutionMode::Cloud
            && installed.local(local) == crate::engine::Model::Current
            && pack.mode(p) != crate::application::LocalModelMode::Off;
        let label = local.label();
        return if available {
            label.into()
        } else {
            format!("{label}（不可用）")
        };
    }
    if let Some(extra) = crate::packs::find_installed_extra_pack(raw)
        && extra.kind() == crate::packs::ExtraPackKind::Polish
    {
        let available = p.execution != ExecutionMode::Cloud
            && installed.text_engine
            && extra.mode(p) != crate::application::LocalModelMode::Off;
        let name = extra.display_name();
        return if available {
            name
        } else {
            format!("{name}（不可用）")
        };
    }
    if let Some(svc) = p.services.iter().find(|s| s.id == raw) {
        return if p.execution != ExecutionMode::Local {
            svc.title()
        } else {
            format!("{}（不可用）", svc.title())
        };
    }
    format!("{raw}（不可用）")
}

fn summarize(prefs: &Preferences, installed: engine::Models, p: &Profile) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(asr) = p.asr_model.as_deref() {
        parts.push(asr_label(prefs, installed, Some(asr)));
    }
    if let Some(llm) = p.llm_route.as_deref() {
        parts.push(llm_label(prefs, installed, Some(llm)));
    }
    match p.screen_context {
        Some(true) => parts.push("开读屏".into()),
        Some(false) => parts.push("关读屏".into()),
        None => {}
    }
    if p.screen_context != Some(false) && p.redaction == Some(false) {
        parts.push("不脱敏".into());
    }
    if p.context_note.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        parts.push("含背景说明".into());
    }
    if p.processing_mode != ProfileProcessingMode::Inherit {
        parts.push(p.processing_mode.short_label().into());
    }
    if !p.processing_mode.skips_smart() {
        if let Some(lvl) = p.polish_level {
            parts.push(
                match lvl {
                    1 => "轻整理",
                    2 => "高整理",
                    _ => "中整理",
                }
                .into(),
            );
        }
        if let Some(tid) = p.smart_template_id.as_deref()
            && let Some(tpl) = prefs.polish_templates.items.iter().find(|t| t.id == tid)
        {
            parts.push(tpl.label().to_owned());
        }
        if let Some(auto) = p.auto_intent {
            parts.push(if auto { "开意图识别" } else { "仅听写" }.into());
        }
    }
    if let Some(paste) = p.inject_paste {
        parts.push(if paste { "粘贴输入" } else { "逐字输入" }.into());
    }
    if parts.is_empty() {
        "全部跟随全局设置".into()
    } else {
        parts.join(" · ")
    }
}

#[derive(Clone)]
struct GroupedModelOption {
    group: String,
    brand: Option<String>,
    value: String,
    model_id: String,
    label: String,
    price: Option<String>,
    has_token_price: bool,
    asr_mode: Option<u8>,
    is_acp: bool,
}

fn service_brand(p: &Preferences, svc: &crate::application::Service) -> Option<String> {
    if svc.endpoint.starts_with("plugin:") {
        return p
            .find_plugin_llm(svc)
            .map(|(ext, _)| {
                ext.credential_provider
                    .clone()
                    .unwrap_or_else(|| ext.provider.clone())
            })
            .or_else(|| Some("plugin".into()));
    }
    if svc.endpoint.starts_with("acp:") {
        return p
            .find_acp_provider(svc)
            .map(|cp| cp.kind.clone())
            .or_else(|| Some(svc.endpoint.clone()));
    }
    if let Some(pid) = svc.provider_id.as_deref() {
        return Some(
            p.custom_providers
                .iter()
                .find(|cp| cp.id == pid)
                .map(|cp| cp.kind.clone())
                .unwrap_or_else(|| pid.to_owned()),
        );
    }
    Some(services::service_adapter(svc).to_owned())
}

fn asr_brand(p: &Preferences, cur: Option<&str>) -> Option<String> {
    let key = cur?.trim();
    if key.is_empty() {
        return None;
    }
    if key == crate::engine::cloud::APPLE_SPEECH_MODEL_ID
        || SpeechModel::ALL.into_iter().any(|m| m.key() == key)
        || crate::packs::find_installed_extra_pack(key)
            .is_some_and(|e| e.kind() == crate::packs::ExtraPackKind::Asr)
    {
        return Some("local".into());
    }
    if let Some(m) = engine::cloud::models().find(|m| m.id == key) {
        return Some(m.provider_id.clone());
    }
    if let Some(c) = p
        .custom_asr_choices(Recognition::Dictation)
        .into_iter()
        .find(|c| c.id == key)
    {
        return Some(
            p.custom_providers
                .iter()
                .find(|cp| cp.id == c.provider)
                .map(|cp| cp.kind.clone())
                .unwrap_or(c.provider),
        );
    }
    if let Some(ext) = p
        .plugin_choices(Some(Recognition::Dictation))
        .find(|ext| ext.id == key)
    {
        return Some(
            ext.credential_provider
                .unwrap_or_else(|| format!("plugin:{}", ext.id)),
        );
    }
    None
}

fn llm_brand(p: &Preferences, cur: Option<&str>) -> Option<String> {
    let key = cur?.trim();
    if key.is_empty() {
        return None;
    }
    if Polish::ALL.into_iter().any(|tier| tier.key() == key)
        || crate::packs::find_installed_extra_pack(key)
            .is_some_and(|e| e.kind() == crate::packs::ExtraPackKind::Polish)
    {
        return Some("local".into());
    }
    p.services
        .iter()
        .find(|svc| svc.id == key)
        .and_then(|svc| service_brand(p, svc))
}

fn option_group_icon(group: &str, brand: Option<&str>, size: f32) -> AnyElement {
    let t = theme();
    const SPARKLES: &str = "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0zM20 3v4M22 5h-4M4 17v2M5 18H3";
    match brand {
        Some("plugin") => glyph(crate::plugins::ICON, t.muted, size).into_element(),
        Some(b) if !b.is_empty() => crate::provider::brand(b, size).into_element(),
        _ if group == "通用" || group == "默认" => glyph(SPARKLES, t.subtle, size).into_element(),
        _ => glyph(icon_path(Page::Models), t.subtle, size).into_element(),
    }
}

/// 方案级双栏分组模型选择器（对齐 ui/src/features/models/ModelPicker.tsx：左侧来源分组 + 右侧搜索、模式筛选、分组表头、键盘导航与底部管理入口）。
fn dual_column_model_select(
    s: Studio,
    aria_label: &'static str,
    width: f32,
    current_label: impl Fn() -> String + Copy + 'static,
    current_brand: impl Fn() -> Option<String> + Copy + 'static,
    options: impl Fn() -> Vec<GroupedModelOption> + Copy + 'static,
    selected_value: impl Fn() -> String + Copy + 'static,
    on_select: impl Fn(String) + Copy + 'static,
) -> View {
    let t = theme();
    let open = signal(false);
    let active_group = signal(String::new());
    let query = signal(String::new());
    let mode_filter = signal(0usize);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let snapshot = stored(Vec::<GroupedModelOption>::new());
    let snap_groups = stored(Vec::<(String, Option<String>)>::new());
    let place_up = signal(false);
    let close = move || {
        open.set(false);
        query.set(String::new());
        mode_filter.set(0);
        cursor.set(None);
    };
    let toggle = move || {
        if open.get_untracked() {
            close();
            return;
        }
        let all = options();
        let mut groups: Vec<(String, Option<String>)> = Vec::new();
        for o in &all {
            if !groups.iter().any(|(g, _)| g == &o.group) {
                groups.push((o.group.clone(), o.brand.clone()));
            }
        }
        let ordered_sources = s.prefs.with_untracked(crate::model_sources::picker_sources);
        let group_rank = |name: &str, brand: Option<&str>| -> usize {
            if name == "默认" || name == "通用" {
                return 0;
            }
            ordered_sources
                .iter()
                .position(|src| src.name == name)
                .or_else(|| {
                    brand.and_then(|b| {
                        (!b.is_empty()).then(|| {
                            ordered_sources
                                .iter()
                                .position(|src| src.key == b || src.brand == b)
                        })?
                    })
                })
                .map(|idx| idx + 1)
                .unwrap_or(usize::MAX)
        };
        groups.sort_by_key(|(g, b)| group_rank(g, b.as_deref()));
        let mut sorted_all = Vec::with_capacity(all.len());
        for (g, _) in &groups {
            for o in &all {
                if &o.group == g {
                    sorted_all.push(o.clone());
                }
            }
        }
        let cur = selected_value();
        cursor.set(sorted_all.iter().position(|o| o.value == cur));
        snapshot.replace(sorted_all);
        snap_groups.replace(groups);
        active_group.set(String::new());
        query.set(String::new());
        mode_filter.set(0);
        let vp_h = window().height.0;
        spawn(async move {
            if let Some(m) = anchor.measure().await {
                let below = vp_h - (m.page.y.0 + m.frame.size.height.0);
                let _ = place_up.try_set(below < 440. && m.page.y.0 > below);
            }
        });
        open.set(true);
    };
    let matches_option = |o: &GroupedModelOption, q: &str, mf: usize| -> bool {
        let mode_ok = mf == 0 || o.asr_mode == Some(mf as u8);
        if !mode_ok {
            return false;
        }
        if q.is_empty() {
            return true;
        }
        let lbl_tr = crate::i18n::t(&o.label);
        let grp_tr = crate::i18n::t(&o.group);
        o.label.to_lowercase().contains(q)
            || lbl_tr.to_lowercase().contains(q)
            || o.group.to_lowercase().contains(q)
            || grp_tr.to_lowercase().contains(q)
            || o.value.to_lowercase().contains(q)
            || o.model_id.to_lowercase().contains(q)
    };
    let filtered_items = move || -> Vec<GroupedModelOption> {
        let cur_g = active_group.get_untracked();
        let q = query.get_untracked().trim().to_lowercase();
        let mf = mode_filter.get_untracked();
        snapshot.with(|list| {
            list.iter()
                .filter(|o| (cur_g.is_empty() || o.group == cur_g) && matches_option(o, &q, mf))
                .cloned()
                .collect()
        })
    };

    effect(move || {
        if !s.foreground.get() && open.get_untracked() {
            close();
        }
    });

    view()
        .child(
            action(aria_label, toggle)
                .element_ref(&anchor)
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..Default::default()
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp") && !open.get_untracked() {
                        toggle();
                    }
                })
                .w(px(width))
                .max_w(px(width))
                .h(px(30.))
                .px(px(8.))
                .rounded(px(6.))
                .bg(move || -> AdaptiveColor {
                    if open.get() {
                        t.hover_bg().into()
                    } else {
                        rgba(0).into()
                    }
                })
                .hover(move |v| v.bg(t.hover_bg()))
                .justify_between()
                .gap(px(6.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_1()
                        .min_w(px(0.))
                        .child(dynamic(move || match current_brand() {
                            Some(b) if b == "plugin" => {
                                glyph(crate::plugins::ICON, t.muted, 14.).into_element()
                            }
                            Some(b) if !b.is_empty() => {
                                crate::provider::brand(&b, 14.).into_element()
                            }
                            _ => view().into_element(),
                        }))
                        .child(dynamic(move || {
                            line(current_label(), 13., t.fg)
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                        })),
                )
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                        .child(glyph(DOWN, t.muted, 13.)),
                ),
        )
        .child(dynamic(move || {
            if !open.get() || outgoing() {
                return view().into_element();
            }
            for (key, forward) in [("down", true), ("up", false)] {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        ..Default::default()
                    },
                    move |_| {
                        if !open.get_untracked() {
                            return;
                        }
                        let len = filtered_items().len();
                        if len == 0 {
                            return;
                        }
                        cursor.update(|c| {
                            *c = Some(match (*c, forward) {
                                (None, true) => 0,
                                (None, false) => len - 1,
                                (Some(i), true) => (i + 1) % len,
                                (Some(i), false) => (i + len - 1) % len,
                            });
                        });
                    },
                );
            }
            let submit_search = move || {
                if !open.get_untracked() {
                    return;
                }
                let items = filtered_items();
                let idx = cursor.get_untracked().unwrap_or(0);
                if let Some(item) = items.get(idx) {
                    on_select(item.value.clone());
                    close();
                    anchor.focus();
                }
            };
            let groups = snap_groups.get();
            let show_mode_filter = snapshot.with(|list| list.iter().any(|o| o.asr_mode.is_some()));
            let right_scroll = element_ref();
            let did_scroll_sel = stored(false);
            let initial_sel_idx = cursor.get_untracked();
            let up = place_up.get();
            let placement = if up {
                Placement::Top
            } else {
                Placement::Bottom
            };
            overlay()
                .anchor(&anchor)
                .placement(placement)
                .align(Align::Start)
                .offset(px(4.))
                .margin(px(8.))
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus();
                })
                .child(slide(
                    view()
                        .role(AccessibilityRole::Dialog)
                        .label(crate::i18n::t(aria_label).into_owned())
                        .w(px(640.))
                        .max_w(relative(0.92))
                        .h(px(440.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .shadow(menu_shadow())
                        .flex_col()
                        .on_layout(move |_: &Bounds<Points>| {
                            if !did_scroll_sel.replace(true)
                                && let Some(idx) = initial_sel_idx
                                && idx > 3
                            {
                                right_scroll.scroll_to(
                                    point(px(0.), px(((idx - 2) as f32) * 34.)),
                                    false,
                                );
                            }
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .p(px(12.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .relative()
                                        .justify_center()
                                        .child(
                                            nsh_core::element::input()
                                                .label(crate::i18n::t("搜索模型").into_owned())
                                                .placeholder(
                                                    crate::i18n::t("搜索模型名称或供应商…")
                                                        .into_owned(),
                                                )
                                                .auto_focus(!s.preview)
                                                .value(move || query.get())
                                                .on_change(move |v: &str| {
                                                    cursor.set(None);
                                                    query.set(v.to_owned());
                                                })
                                                .on_submit(move |_: &str| submit_search())
                                                .font_family(FONT)
                                                .text_size(px(13.))
                                                .text_color(rgb(t.fg))
                                                .h(px(32.))
                                                .pl(px(36.))
                                                .pr(px(8.))
                                                .rounded(px(6.))
                                                .bg(t.surface_bg())
                                                .border_1()
                                                .border_color(rgb(t.edge))
                                                .focus(move |v| v.border_color(rgb(t.accent))),
                                        )
                                        .child(
                                            view()
                                                .absolute()
                                                .left(px(12.))
                                                .pointer_events(PointerEvents::None)
                                                .child(glyph(
                                                    "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0m-2 6 6 6",
                                                    t.faint,
                                                    16.,
                                                )),
                                        ),
                                )
                                .when(show_mode_filter, |v| {
                                    v.child(fitted_segments(
                                        &["全部", "实时", "非实时"],
                                        move || mode_filter.get(),
                                        move |i| {
                                            cursor.set(None);
                                            mode_filter.set(i);
                                            right_scroll
                                                .scroll_to(point(px(0.), px(0.)), false);
                                        },
                                    ))
                                }),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.))
                                .flex_row()
                                .child(
                                    scroll()
                                        .w(px(160.))
                                        .flex_none()
                                        .border_r_1()
                                        .border_color(rgb(t.line))
                                        .p(px(8.))
                                        .child(dynamic(move || {
                                            let cur_g = active_group.get();
                                            let q = query.get().trim().to_lowercase();
                                            let mf = mode_filter.get();
                                            let total_matches = snapshot.with(|list| {
                                                list.iter()
                                                    .filter(|o| matches_option(o, &q, mf))
                                                    .count()
                                            });
                                            let all_aria = if crate::i18n::current()
                                                == crate::i18n::Locale::En
                                            {
                                                format!(
                                                    "{}, {} {}",
                                                    crate::i18n::t("全部"),
                                                    total_matches,
                                                    if total_matches == 1 {
                                                        "model"
                                                    } else {
                                                        "models"
                                                    }
                                                )
                                            } else {
                                                format!(
                                                    "{}，{} {}",
                                                    crate::i18n::t("全部"),
                                                    total_matches,
                                                    crate::i18n::t("个模型")
                                                )
                                            };
                                            let mut col = view().gap(px(2.)).child(
                                                action("全部", move || {
                                                    cursor.set(None);
                                                    active_group.set(String::new());
                                                    right_scroll.scroll_to(
                                                        point(px(0.), px(0.)),
                                                        false,
                                                    );
                                                })
                                                .label(all_aria)
                                                .accessibility_state(AccessibilityState {
                                                    pressed: Some(if cur_g.is_empty() {
                                                        nsh_core::Checked::True
                                                    } else {
                                                        nsh_core::Checked::False
                                                    }),
                                                    ..Default::default()
                                                })
                                                .h(px(32.))
                                                .w_full()
                                                .px(px(8.))
                                                .rounded(px(6.))
                                                .gap(px(8.))
                                                .justify_start()
                                                .when(cur_g.is_empty(), |v| v.bg(t.hover_bg()))
                                                .child(glyph(GRID, t.subtle, 14.))
                                                .child(
                                                    line(
                                                        "全部",
                                                        13.,
                                                        if cur_g.is_empty() {
                                                            t.fg
                                                        } else {
                                                            t.muted
                                                        },
                                                    )
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .truncate(),
                                                )
                                                .child(
                                                    text(total_matches.to_string())
                                                        .font_family(FONT)
                                                        .text_size(px(12.))
                                                        .text_color(rgb(t.subtle)),
                                                ),
                                            );
                                            for (g, brand) in &groups {
                                                let g_click = g.clone();
                                                let active = cur_g == *g;
                                                let g_count = snapshot.with(|list| {
                                                    list.iter()
                                                        .filter(|o| {
                                                            o.group == *g
                                                                && matches_option(o, &q, mf)
                                                        })
                                                        .count()
                                                });
                                                let g_aria = if crate::i18n::current()
                                                    == crate::i18n::Locale::En
                                                {
                                                    format!(
                                                        "{}, {} {}",
                                                        crate::i18n::t(g),
                                                        g_count,
                                                        if g_count == 1 { "model" } else { "models" }
                                                    )
                                                } else {
                                                    format!(
                                                        "{}，{} {}",
                                                        crate::i18n::t(g),
                                                        g_count,
                                                        crate::i18n::t("个模型")
                                                    )
                                                };
                                                col = col.child(
                                                    action(g, move || {
                                                        cursor.set(None);
                                                        active_group.set(g_click.clone());
                                                        right_scroll.scroll_to(
                                                            point(px(0.), px(0.)),
                                                            false,
                                                        );
                                                    })
                                                    .label(g_aria)
                                                    .accessibility_state(AccessibilityState {
                                                        pressed: Some(if active {
                                                            nsh_core::Checked::True
                                                        } else {
                                                            nsh_core::Checked::False
                                                        }),
                                                        ..Default::default()
                                                    })
                                                    .h(px(32.))
                                                    .w_full()
                                                    .px(px(8.))
                                                    .rounded(px(6.))
                                                    .gap(px(8.))
                                                    .justify_start()
                                                    .opacity(if g_count == 0 && !active {
                                                        0.5_f32
                                                    } else {
                                                        1.0_f32
                                                    })
                                                    .when(active, |v| v.bg(t.hover_bg()))
                                                    .child(option_group_icon(
                                                        g,
                                                        brand.as_deref(),
                                                        14.,
                                                    ))
                                                    .child(
                                                        line(
                                                            g.clone(),
                                                            13.,
                                                            if active { t.fg } else { t.muted },
                                                        )
                                                        .flex_1()
                                                        .min_w(px(0.))
                                                        .truncate(),
                                                    )
                                                    .child(
                                                        text(g_count.to_string())
                                                            .font_family(FONT)
                                                            .text_size(px(12.))
                                                            .text_color(rgb(t.subtle)),
                                                    ),
                                                );
                                            }
                                            col
                                        })),
                                )
                                .child(
                                    scroll()
                                        .element_ref(&right_scroll)
                                        .role(AccessibilityRole::Listbox)
                                        .label(crate::i18n::t(aria_label).into_owned())
                                        .flex_1()
                                        .min_w(px(0.))
                                        .p(px(8.))
                                        .child(dynamic(move || {
                                            let cur_g = active_group.get();
                                            let q = query.get().trim().to_lowercase();
                                            let mf = mode_filter.get();
                                            let cur_val = selected_value();
                                            let cur_idx = cursor.get();
                                            let items: Vec<GroupedModelOption> = snapshot
                                                .with(|list| {
                                                    list.iter()
                                                        .filter(|o| {
                                                            let group_ok = cur_g.is_empty()
                                                                || o.group == cur_g;
                                                            group_ok && matches_option(o, &q, mf)
                                                        })
                                                        .cloned()
                                                        .collect()
                                                });
                                            if items.is_empty() {
                                                return view()
                                                    .px(px(12.))
                                                    .py(px(8.))
                                                    .child(line("没有符合条件的模型", 13., t.muted));
                                            }
                                            let mut rows_out = Vec::<AnyElement>::new();
                                            let mut last_group = None::<String>;
                                            for (idx, item) in items.iter().enumerate() {
                                                if last_group.as_deref() != Some(item.group.as_str())
                                                {
                                                    let is_first = last_group.is_none();
                                                    last_group = Some(item.group.clone());
                                                    let group_has_token_price = items.iter().any(|o| {
                                                        o.group == item.group && o.has_token_price
                                                    });
                                                    rows_out.push(
                                                        view()
                                                            .when(!is_first, |v| {
                                                                v.mt(px(4.))
                                                                    .pt(px(4.))
                                                                    .border_t_1()
                                                                    .border_color(rgb(t.line))
                                                            })
                                                            .child(
                                                                view()
                                                                    .h(px(30.))
                                                                    .px(px(12.))
                                                                    .gap(px(6.))
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap(px(6.))
                                                                            .min_w(px(0.))
                                                                            .child(
                                                                                option_group_icon(
                                                                                    &item.group,
                                                                                    item.brand
                                                                                        .as_deref(),
                                                                                    14.,
                                                                                ),
                                                                            )
                                                                            .child(
                                                                                line(
                                                                                    &item.group,
                                                                                    12.,
                                                                                    t.subtle,
                                                                                )
                                                                                .truncate(),
                                                                            ),
                                                                    )
                                                                    .when(
                                                                        group_has_token_price,
                                                                        |v| {
                                                                            v.child(line(
                                                                                "每百万 token 输入 / 输出",
                                                                                11.5,
                                                                                t.subtle,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                            .into_element(),
                                                    );
                                                }
                                                let is_sel = item.value == cur_val;
                                                let active = cur_idx.map_or(is_sel, |c| c == idx);
                                                let val = item.value.clone();
                                                let item_label = item.label.clone();
                                                let item_price = item.price.clone();
                                                let item_asr_mode = item.asr_mode;
                                                let item_is_acp = item.is_acp;
                                                rows_out.push(
                                                    action(&item_label, move || {
                                                        on_select(val.clone());
                                                        close();
                                                        anchor.focus();
                                                    })
                                                    .role(AccessibilityRole::Option)
                                                    .accessibility_state(AccessibilityState {
                                                        selected: is_sel,
                                                        ..Default::default()
                                                    })
                                                    .tooltip(tip(&item_label))
                                                    .h(px(36.))
                                                    .w_full()
                                                    .px(px(12.))
                                                    .rounded(px(7.))
                                                    .justify_start()
                                                    .gap(px(8.))
                                                    .when(active, |v| {
                                                        v.bg(t.subpanel_bg())
                                                            .hover(move |v| v.bg(t.subpanel_bg()))
                                                    })
                                                    .when(!active, |v| {
                                                        v.hover(move |v| v.bg(t.hover_bg()))
                                                    })
                                                    .child(
                                                        view()
                                                            .flex_none()
                                                            .w(px(14.))
                                                            .items_center()
                                                            .justify_center()
                                                            .when(active, |c| {
                                                                c.child(glyph(CHECK, t.accent, 14.))
                                                            }),
                                                    )
                                                    .child(
                                                        line(
                                                            item_label,
                                                            13.,
                                                            if active { t.fg } else { t.muted },
                                                        )
                                                        .when(active, |l| {
                                                            l.font_weight(FontWeight::MEDIUM)
                                                        })
                                                        .min_w(px(0.))
                                                        .flex_1()
                                                        .truncate(),
                                                    )
                                                    .when_some(item_price, |v, p| {
                                                        v.child(
                                                            text(crate::i18n::t(&p).into_owned())
                                                                .font_family(MONO_FONT)
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(t.subtle)),
                                                        )
                                                    })
                                                    .when_some(item_asr_mode, |v, m| {
                                                        v.child(
                                                            view()
                                                                .rounded(px(4.))
                                                                .bg(if active {
                                                                    t.surface_bg()
                                                                } else {
                                                                    t.subpanel_bg()
                                                                })
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .child(line(
                                                                    if m == 2 {
                                                                        "非实时"
                                                                    } else {
                                                                        "实时"
                                                                    },
                                                                    11.,
                                                                    t.subtle,
                                                                )),
                                                        )
                                                    })
                                                    .when(item_is_acp, |v| {
                                                        v.child(
                                                            view()
                                                                .rounded(px(4.))
                                                                .bg(if active {
                                                                    t.surface_bg()
                                                                } else {
                                                                    t.subpanel_bg()
                                                                })
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .child(line("ACP", 10., t.subtle)),
                                                        )
                                                    })
                                                    .into_element(),
                                                );
                                            }
                                            view().flex_col().children(rows_out)
                                        })),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .px(px(10.))
                                .py(px(8.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .child(button("管理模型", false, move || {
                                    let grp = active_group.get_untracked();
                                    let matched_src = if !grp.is_empty() {
                                        s.prefs.with_untracked(|p| {
                                            crate::model_sources::picker_sources(p)
                                                .into_iter()
                                                .find(|src| src.name == grp)
                                        })
                                    } else {
                                        None
                                    };
                                    close();
                                    if s.try_go(Page::Models) {
                                        if let Some(src) = matched_src {
                                            let is_standalone_plugin = src.tab
                                                == crate::plugins::TAB
                                                && src.key.starts_with("plugin:");
                                            if src.tab == crate::provider::CUSTOM_TAB
                                                || is_standalone_plugin
                                            {
                                                s.active_custom_provider.set(Some(src.key));
                                            } else {
                                                s.active_custom_provider.set(None);
                                            }
                                            if src.tab != usize::MAX
                                                && src.tab != crate::model_sources::OTHER_TAB
                                            {
                                                s.tab.set(src.tab);
                                            } else {
                                                s.tab.set(0);
                                            }
                                        } else {
                                            s.active_custom_provider.set(None);
                                            s.tab.set(0);
                                        }
                                    }
                                })),
                        ),
                    if up { 4. } else { -4. },
                    true,
                    180.,
                ))
                .into_element()
        }))
}

/// 独立浮层下拉选择器：仅在展开且非退场时挂载 `overlay()`，支持窗口底边自动上翻、完整 Combobox/Listbox 无障碍属性、方向键/回车选择与焦点恢复。
pub(crate) fn popup_select(
    aria_label: &'static str,
    width: f32,
    current_label: impl Fn() -> String + Copy + 'static,
    options: impl Fn() -> Vec<(String, String)> + Copy + 'static,
    selected_value: impl Fn() -> String + Copy + 'static,
    on_select: impl Fn(String) + Copy + 'static,
) -> View {
    let t = theme();
    let open = signal(false);
    let place_up = signal(false);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let close = move || {
        open.set(false);
        cursor.set(None);
    };
    let toggle = move || {
        if open.get_untracked() {
            close();
            return;
        }
        let cur = selected_value();
        let list = options();
        cursor.set(list.iter().position(|(v, _)| *v == cur));
        open.set(true);
        spawn(async move {
            if let (Some(rect), Some(win)) = (
                anchor.measure().await,
                nsh_core::element::desktop::window_state(),
            ) {
                let below = (win.bounds.size.height.0
                    - (rect.page.y.0 + rect.frame.size.height.0)
                    - 16.)
                    .max(0.);
                let above = (rect.page.y.0 - 16.).max(0.);
                place_up.try_set(below < 180. && above > below);
            }
        });
    };
    view()
        .relative()
        .w(px(width))
        .child(
            action(aria_label, toggle)
                .element_ref(&anchor)
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..Default::default()
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp") && !open.get_untracked() {
                        toggle();
                    }
                })
                .w_full()
                .h(px(30.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(move || rgb(if open.get() { t.accent } else { t.edge }))
                .bg(t.surface_bg())
                .shadow(control_shadow())
                .hover(move |v| v.border_color(rgb(t.accent)))
                .justify_between()
                .gap(px(6.))
                .child(dynamic(move || {
                    line(current_label(), 12.5, t.fg)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                }))
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                        .child(glyph(CHEVRON_DOWN, t.muted, 13.)),
                ),
        )
        .child(dynamic(move || {
            if !open.get() || outgoing() {
                return view().into_element();
            }
            let current = selected_value();
            let list = options();
            let count = list.len();
            let values_enter: Vec<String> = list.iter().map(|(v, _)| v.clone()).collect();
            for (key, forward) in [("down", true), ("up", false)] {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::NotEditing,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| {
                        if count == 0 || !open.get_untracked() {
                            return;
                        }
                        cursor.update(|c| {
                            *c = Some(match (*c, forward) {
                                (None, true) => 0,
                                (None, false) => count - 1,
                                (Some(i), true) => (i + 1) % count,
                                (Some(i), false) => (i + count - 1) % count,
                            });
                        });
                    },
                );
            }
            on_key_with(
                "enter",
                KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if !open.get_untracked() {
                        return;
                    }
                    if let Some(i) = cursor.get_untracked()
                        && let Some(v) = values_enter.get(i)
                    {
                        on_select(v.clone());
                        close();
                        anchor.focus();
                    }
                },
            );
            let up = place_up.get();
            let placement = if up {
                Placement::Top
            } else {
                Placement::Bottom
            };
            let font = format!("12.5px {FONT}");
            let natural_w = list
                .iter()
                .map(|(_, lbl)| measure_text(&font, &crate::i18n::t(lbl)).0.ceil() + 44.)
                .fold(width.max(220.), f32::max)
                .min((window().width.0 - 32.).max(width.max(220.)));
            overlay()
                .anchor(&anchor)
                .placement(placement)
                .align(Align::Start)
                .offset(px(4.))
                .margin(px(8.))
                .on_cancel(move || {
                    close();
                    anchor.focus();
                })
                .on_press_outside(move |_: &Point<Points>| close())
                .child(slide(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .label(crate::i18n::t(aria_label).into_owned())
                        .w(px(natural_w))
                        .max_h(px(280.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .shadow(menu_shadow())
                        .p(px(4.))
                        .child(
                            scroll().max_h(px(270.)).child(
                                view().children(list.into_iter().enumerate().map(
                                    move |(idx, (val, lbl))| {
                                        let active = val == current;
                                        let chosen = val.clone();
                                        action(&lbl, move || {
                                            on_select(chosen.clone());
                                            close();
                                            anchor.focus();
                                        })
                                        .role(AccessibilityRole::Option)
                                        .accessibility_state(AccessibilityState {
                                            selected: active,
                                            ..Default::default()
                                        })
                                        .h(px(30.))
                                        .w_full()
                                        .px(px(8.))
                                        .rounded(px(4.))
                                        .justify_between()
                                        .gap(px(6.))
                                        .bg(move || -> AdaptiveColor {
                                            if active {
                                                rgb(accent()).into()
                                            } else if cursor.get() == Some(idx) {
                                                t.hover_bg().into()
                                            } else {
                                                rgba(0).into()
                                            }
                                        })
                                        .when(!active, |v| v.hover(move |v| v.bg(t.hover_bg())))
                                        .child(
                                            line(
                                                lbl,
                                                12.5,
                                                if active { on_accent() } else { t.fg },
                                            )
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate(),
                                        )
                                        .when(active, |v| {
                                            v.child(
                                                view()
                                                    .w(px(5.))
                                                    .h(px(5.))
                                                    .rounded_full()
                                                    .bg(rgb(on_accent())),
                                            )
                                        })
                                    },
                                )),
                            ),
                        ),
                    if up { 4. } else { -4. },
                    true,
                    140.,
                ))
                .into_element()
        }))
}

fn tri_tabs(
    value: impl Fn() -> Option<bool> + Copy + 'static,
    on_change: impl Fn(Option<bool>) + Copy + 'static,
) -> View {
    fitted_segments(
        &["跟随全局", "开启", "关闭"],
        move || match value() {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        },
        move |i| {
            on_change(match i {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            })
        },
    )
    .max_w(relative(0.74))
}

fn section_toggle(
    title: &'static str,
    summary: impl Fn() -> String + Copy + 'static,
    highlighted: impl Fn() -> bool + Copy + 'static,
    is_open: impl Fn() -> bool + Copy + 'static,
    on_toggle: impl Fn() + Copy + 'static,
    body: impl Fn() -> View + 'static,
) -> View {
    let t = theme();
    view()
        .mt(px(4.))
        .child(
            action(title, on_toggle)
                .w_full()
                .h(px(34.))
                .px(px(4.))
                .rounded(px(6.))
                .justify_between()
                .hover(move |v| v.bg(t.hover_bg()))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(dynamic(move || {
                            glyph(
                                if is_open() {
                                    CHEVRON_DOWN
                                } else {
                                    CHEVRON_RIGHT
                                },
                                t.subtle,
                                13.,
                            )
                        }))
                        .child(line(title, 13., t.fg).font_weight(FontWeight::MEDIUM)),
                )
                .child(dynamic(move || {
                    line(
                        summary(),
                        12.,
                        if highlighted() { t.accent } else { t.subtle },
                    )
                })),
        )
        .child(when(
            is_open,
            move || slide(view().pl(px(16.)).pb(px(6.)).child(body()), -4., true, 150.),
        ))
}

/// 专业模式页眉右侧动作：「从预设创建」独立浮层菜单 + 「新建方案」主按钮。
pub fn header_actions(s: Studio) -> View {
    let t = theme();
    let menu_open = signal(false);
    let place_up = signal(false);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let at_limit = move || s.prefs.with(|p| p.profiles.len() >= MAX_DICTATION_PROFILES);
    let close_menu = move || {
        menu_open.set(false);
        cursor.set(None);
    };
    let toggle_menu = move || {
        if menu_open.get_untracked() {
            close_menu();
            return;
        }
        cursor.set(Some(0));
        menu_open.set(true);
        spawn(async move {
            if let (Some(rect), Some(win)) = (
                anchor.measure().await,
                nsh_core::element::desktop::window_state(),
            ) {
                let below = (win.bounds.size.height.0
                    - (rect.page.y.0 + rect.frame.size.height.0)
                    - 16.)
                    .max(0.);
                let above = (rect.page.y.0 - 16.).max(0.);
                place_up.try_set(below < 220. && above > below);
            }
        });
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            view()
                .relative()
                .child(
                    secondary("从预设创建", toggle_menu)
                        .element_ref(&anchor)
                        .role(AccessibilityRole::Combobox)
                        .accessibility_state(move || AccessibilityState {
                            disabled: at_limit(),
                            expanded: Some(menu_open.get()),
                            has_popup: true,
                            ..Default::default()
                        })
                        .on_key_down(move |e: &KeyEvent| {
                            if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp")
                                && !menu_open.get_untracked()
                            {
                                toggle_menu();
                            }
                        })
                        .disabled(at_limit)
                        .gap(px(4.))
                        .child(glyph(CHEVRON_DOWN, t.muted, 13.)),
                )
                .child(dynamic(move || {
                    if !menu_open.get() || outgoing() {
                        return view().into_element();
                    }
                    let count = PRESETS.len();
                    for (key, forward) in [("down", true), ("up", false)] {
                        on_key_with(
                            key,
                            KeyOptions {
                                when: nsh_core::keymap::When::NotEditing,
                                for_focus: true,
                                ..Default::default()
                            },
                            move |_| {
                                if count == 0 || !menu_open.get_untracked() {
                                    return;
                                }
                                cursor.update(|c| {
                                    *c = Some(match (*c, forward) {
                                        (None, true) => 0,
                                        (None, false) => count - 1,
                                        (Some(i), true) => (i + 1) % count,
                                        (Some(i), false) => (i + count - 1) % count,
                                    });
                                });
                            },
                        );
                    }
                    on_key_with(
                        "enter",
                        KeyOptions {
                            when: nsh_core::keymap::When::NotEditing,
                            for_focus: true,
                            ..Default::default()
                        },
                        move |_| {
                            if !menu_open.get_untracked() {
                                return;
                            }
                            if let Some(i) = cursor.get_untracked()
                                && let Some(preset) = PRESETS.get(i)
                            {
                                close_menu();
                                anchor.focus();
                                add_profile(s, (preset.build)(s), Some(s.editing_profile));
                            }
                        },
                    );
                    let up = place_up.get();
                    overlay()
                        .anchor(&anchor)
                        .placement(if up { Placement::Top } else { Placement::Bottom })
                        .align(Align::Start)
                        .offset(px(4.))
                        .margin(px(8.))
                        .on_cancel(move || {
                            close_menu();
                            anchor.focus();
                        })
                        .on_press_outside(move |_: &Point<Points>| close_menu())
                        .child(
                            view()
                                .role(AccessibilityRole::Listbox)
                                .label(crate::i18n::t("从预设创建").into_owned())
                                .w(px(268.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(t.edge))
                                .bg(t.overlay_bg())
                                .when(t.glass, |v| v.backdrop_blur(px(12.)))
                                .shadow(menu_shadow())
                                .p(px(4.))
                                .children(PRESETS.into_iter().enumerate().map(move |(idx, preset)| {
                                    let highlighted = move || cursor.get() == Some(idx);
                                    action(preset.title, move || {
                                        close_menu();
                                        anchor.focus();
                                        add_profile(
                                            s,
                                            (preset.build)(s),
                                            Some(s.editing_profile),
                                        );
                                    })
                                    .role(AccessibilityRole::Option)
                                    .accessibility_state(move || AccessibilityState {
                                        selected: highlighted(),
                                        ..Default::default()
                                    })
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .h(Length::Auto)
                                    .rounded(px(4.))
                                    .items_start()
                                    .bg(move || -> AdaptiveColor {
                                        if highlighted() {
                                            t.hover_bg().into()
                                        } else {
                                            rgba(0).into()
                                        }
                                    })
                                    .hover(move |v| v.bg(t.hover_bg()))
                                    .child(
                                        view()
                                            .gap(px(2.))
                                            .child(
                                                line(preset.title, 13., t.fg)
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(line(preset.desc, 11.5, t.subtle)),
                                    )
                                })),
                        )
                        .into_element()
                })),
        )
        .child(
            primary_face(action("新建方案", move || {
                add_profile(s, Profile::default(), Some(s.editing_profile));
            }))
            .h(px(28.))
            .gap(px(5.))
            .disabled(at_limit)
            .child(glyph("M12 5v14M5 12h14", on_accent(), 14.))
            .child(line("新建方案", 12.5, on_accent())),
        )
}

pub fn panel(s: Studio) -> View {
    let t = theme();
    if s.preview
        && std::env::args()
            .nth(11)
            .is_some_and(|a| a == "profilesexpanded")
        && s.editing_profile.get_untracked().is_none()
        && let Some(first) = s
            .prefs
            .with_untracked(|p| p.profiles.first().map(|v| v.id.clone()))
    {
        s.editing_profile.set(Some(first));
    }
    let editing = s.editing_profile;
    let sections = signal(std::collections::HashMap::<String, [bool; 3]>::new());
    effect(move || {
        if let Some(id) = editing.get()
            && !sections.with_untracked(|m| m.contains_key(&id))
            && let Some(prof) =
                s.prefs.with_untracked(|p| p.profiles.iter().find(|v| v.id == id).cloned())
        {
            let init_sec = [
                true,
                model_override_count(&prof) > 0,
                output_override_count(&prof) > 0,
            ];
            sections.update(|m| {
                m.entry(id).or_insert(init_sec);
            });
        }
    });
    let ids = computed(move || {
        s.prefs.with(|p| {
            p.profiles
                .iter()
                .map(|v| v.id.clone())
                .collect::<Vec<_>>()
        })
    });

    view().child(dynamic(move || {
        let list = ids.get();
        if list.is_empty() {
            return view()
                .gap(px(16.))
                .child(line(
                    "当前还没有听写方案。可点击右上角「新建方案」自定义，或试试以下预设模板：",
                    13.,
                    t.subtle,
                ))
                .child(
                    view()
                        .gap(px(8.))
                        .children(PRESETS.into_iter().map(move |preset| {
                            action(preset.title, move || {
                                add_profile(s, (preset.build)(s), Some(editing));
                            })
                            .w_full()
                            .h(Length::Auto)
                            .px(px(14.))
                            .py(px(10.))
                            .gap(px(16.))
                            .justify_between()
                            .rounded(px(8.))
                            .border_1()
                            .border_dashed()
                            .border_color(rgb(t.edge))
                            .hover(move |v| {
                                v.border_color(rgb(blend(t.bg, t.accent, 42)))
                                    .bg(t.hover_bg())
                            })
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        line(preset.title, 13.5, t.fg)
                                            .font_weight(FontWeight::MEDIUM)
                                            .flex_none(),
                                    )
                                    .child(
                                        line(preset.desc, 12., t.subtle)
                                            .min_w(px(0.))
                                            .truncate(),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(glyph("M12 5v14M5 12h14", t.muted, 13.5))
                                    .child(
                                        line("添加预设", 12., t.muted)
                                            .font_weight(FontWeight::MEDIUM),
                                    ),
                            )
                        })),
                )
                .into_element();
        }
        let total = list.len();
        view()
            .gap(px(2.))
            .children(
                list.into_iter()
                    .enumerate()
                    .map(move |(index, id)| profile_item(s, id, index, total, editing, sections)),
            )
            .into_element()
    }))
}

fn profile_item(
    s: Studio,
    id: String,
    index: usize,
    total: usize,
    editing: Signal<Option<String>>,
    sections: Signal<std::collections::HashMap<String, [bool; 3]>>,
) -> View {
    let t = theme();
    let pid = stored(id);
    let is_open = computed(move || editing.with(|cur| cur.as_deref() == Some(pid.get().as_str())));

    let sec_open = move |idx: usize| -> bool {
        sections.with(|m| m.get(&pid.get()).copied().unwrap_or([true, false, false])[idx])
    };
    let toggle_sec = move |idx: usize| {
        sections.update(|m| {
            let entry = m.entry(pid.get()).or_insert([true, false, false]);
            entry[idx] = !entry[idx];
        });
    };

    let name_draft = signal(
        s.prefs
            .with_untracked(|p| {
                p.profiles
                    .iter()
                    .find(|v| v.id == pid.get())
                    .map(|v| v.name.clone())
            })
            .unwrap_or_default(),
    );
    let note_draft = signal(
        s.prefs
            .with_untracked(|p| {
                p.profiles
                    .iter()
                    .find(|v| v.id == pid.get())
                    .and_then(|v| v.context_note.clone())
            })
            .unwrap_or_default(),
    );
    let matcher_draft = signal(String::new());
    let apps = signal(Vec::<String>::new());
    let apps_loading = signal(false);
    let apps_err = signal(String::new());

    let refresh_apps = move || {
        crate::scenes::refresh_apps(s, apps_loading, apps_err, move |names| {
            let _ = apps.try_set(names);
        });
    };
    effect(move || {
        if is_open.get() && apps.with_untracked(Vec::is_empty) && !s.preview {
            refresh_apps();
        }
    });

    let read_profile = move || {
        s.prefs.with(|p| {
            p.profiles
                .iter()
                .find(|v| v.id == pid.get())
                .cloned()
        })
    };

    let add_matcher = move |raw: &str| {
        let name = raw.trim().to_owned();
        if name.is_empty() {
            return;
        }
        update_profile(s, &pid.get(), |prof| {
            if prof.matchers.len() >= MAX_PROFILE_MATCHERS {
                s.message
                    .set(format!("单条方案最多添加 {MAX_PROFILE_MATCHERS} 个应用"));
                return;
            }
            if !prof.matchers.iter().any(|m| m.eq_ignore_ascii_case(&name)) {
                prof.matchers.push(name);
            }
        });
    };

    let shortcut_slot = 1000 + index;

    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .min_h(px(54.))
                .px(px(8.))
                .mx(px(-8.))
                .py(px(8.))
                .gap(px(10.))
                .rounded(px(6.))
                .hover(move |v| v.bg(t.hover_bg()))
                .child(checkbox(
                    "启用听写方案",
                    move || read_profile().is_some_and(|p| p.enabled),
                    move || {
                        update_profile(s, &pid.get(), |prof| prof.enabled = !prof.enabled);
                    },
                ))
                .child(
                    action("展开或收起听写方案", move || {
                        let id = pid.get();
                        if editing.with_untracked(|cur| cur.as_deref() == Some(id.as_str())) {
                            editing.set(None);
                        } else {
                            if let Some(prof) = s.prefs.with_untracked(|p| {
                                p.profiles.iter().find(|v| v.id == id).cloned()
                            }) {
                                let init_sec = [
                                    true,
                                    model_override_count(&prof) > 0,
                                    output_override_count(&prof) > 0,
                                ];
                                sections.update(|m| {
                                    m.entry(id.clone()).or_insert(init_sec);
                                });
                                name_draft.set(prof.name);
                                note_draft.set(prof.context_note.unwrap_or_default());
                            }
                            editing.set(Some(id));
                        }
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .h(Length::Auto)
                    .px(px(0.))
                    .items_start()
                    .child(dynamic(move || {
                        let Some(prof) = read_profile() else {
                            return view().into_element();
                        };
                        let installed = s.installed.get();
                        let summary_text = s.prefs.with(|p| summarize(p, installed, &prof));
                        let key_lbl = crate::shortcuts::format_key(&prof.shortcut_key);
                        let mode_lbl = if prof.shortcut_hold {
                            "长按"
                        } else {
                            "单击"
                        };
                        let title_text = if prof.name.trim().is_empty() {
                            "未命名方案".to_owned()
                        } else {
                            prof.name.clone()
                        };
                        view()
                            .w_full()
                            .gap(px(3.))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        line(
                                            title_text,
                                            13.5,
                                            if prof.enabled { t.fg } else { t.subtle },
                                        )
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                    .when(!key_lbl.is_empty(), |v| {
                                        v.child(
                                            view()
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(rgb(blend(t.bg, t.accent, 28)))
                                                .bg(rgb(t.soft))
                                                .px(px(6.))
                                                .py(px(1.))
                                                .child(
                                                    text(format!(
                                                        "{key_lbl} · {}",
                                                        crate::i18n::t(mode_lbl)
                                                    ))
                                                        .font_family(MONO_FONT)
                                                        .text_size(px(11.))
                                                        .text_color(rgb(t.accent)),
                                                ),
                                        )
                                    })
                                    .when(prof.has_matchers(), |v| {
                                        let pill = if prof.matchers.len() == 1 {
                                            prof.matchers[0].clone()
                                        } else {
                                            format!(
                                                "{} +{}",
                                                prof.matchers[0],
                                                prof.matchers.len() - 1
                                            )
                                        };
                                        v.child(
                                            view()
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .bg(t.surface_bg())
                                                .px(px(6.))
                                                .py(px(1.))
                                                .child(line(pill, 11., t.muted)),
                                        )
                                    })
                                    .when(!prof.has_trigger(), |v| {
                                        v.child(line("未配置触发方式", 11., t.warn))
                                    }),
                            )
                            .child(line(summary_text, 12., t.subtle).truncate())
                            .into_element()
                    })),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            tool("上移", CHEVRON_UP, move || {
                                let trimmed_name = name_draft.get_untracked().trim().to_owned();
                                let trimmed_note: String = note_draft
                                    .get_untracked()
                                    .trim()
                                    .chars()
                                    .take(MAX_PROFILE_CONTEXT_NOTE_CHARS)
                                    .collect();
                                update_profile(s, &pid.get(), |prof| {
                                    if !trimmed_name.is_empty() {
                                        prof.name = trimmed_name;
                                    }
                                    prof.context_note =
                                        (!trimmed_note.is_empty()).then_some(trimmed_note);
                                });
                                move_profile(s, &pid.get(), -1);
                            })
                            .w(px(26.))
                            .h(px(26.))
                            .disabled(index == 0),
                        )
                        .child(
                            tool("下移", CHEVRON_DOWN, move || {
                                let trimmed_name = name_draft.get_untracked().trim().to_owned();
                                let trimmed_note: String = note_draft
                                    .get_untracked()
                                    .trim()
                                    .chars()
                                    .take(MAX_PROFILE_CONTEXT_NOTE_CHARS)
                                    .collect();
                                update_profile(s, &pid.get(), |prof| {
                                    if !trimmed_name.is_empty() {
                                        prof.name = trimmed_name;
                                    }
                                    prof.context_note =
                                        (!trimmed_note.is_empty()).then_some(trimmed_note);
                                });
                                move_profile(s, &pid.get(), 1);
                            })
                            .w(px(26.))
                            .h(px(26.))
                            .disabled(index + 1 >= total),
                        )
                        .child(
                            crate::widgets::danger_icon_button("删除听写方案", TRASH, 16., move || {
                                let name = read_profile()
                                    .map(|p| {
                                        if p.name.trim().is_empty() {
                                            "未命名方案".to_owned()
                                        } else {
                                            p.name
                                        }
                                    })
                                    .unwrap_or_else(|| "未命名方案".into());
                                s.pending_delete_profile.set(Some((pid.get(), name)));
                                s.modal.set(Some(DELETE_DIALOG));
                            })
                            .w(px(26.))
                            .h(px(26.)),
                        ),
                ),
        )
        .child(when(
            move || is_open.get(),
            move || {
                slide(
                    view()
                        .pl(px(34.))
                        .pr(px(4.))
                        .pb(px(14.))
                        .gap(px(10.))
                        .child(row(
                            "方案名称",
                            view().w(px(220.)).child(
                                editor(
                                    "方案名称",
                                    "输入方案名称",
                                    30.,
                                    move || name_draft.get(),
                                    move |v| name_draft.set(v.into()),
                                )
                                .on_blur(move || {
                                    let trimmed = name_draft.get_untracked().trim().to_owned();
                                    if trimmed.is_empty() {
                                        let saved = s
                                            .prefs
                                            .with_untracked(|p| {
                                                p.profiles
                                                    .iter()
                                                    .find(|v| v.id == pid.get())
                                                    .map(|v| v.name.clone())
                                            })
                                            .unwrap_or_default();
                                        name_draft.set(saved);
                                    } else {
                                        let clamped: String = trimmed.chars().take(80).collect();
                                        name_draft.set(clamped.clone());
                                        update_profile(s, &pid.get(), |prof| prof.name = clamped);
                                    }
                                })
                                .on_submit(move |val: &str| {
                                    let trimmed = val.trim().to_owned();
                                    if trimmed.is_empty() {
                                        let saved = s
                                            .prefs
                                            .with_untracked(|p| {
                                                p.profiles
                                                    .iter()
                                                    .find(|v| v.id == pid.get())
                                                    .map(|v| v.name.clone())
                                            })
                                            .unwrap_or_default();
                                        name_draft.set(saved);
                                    } else {
                                        let clamped: String = trimmed.chars().take(80).collect();
                                        name_draft.set(clamped.clone());
                                        update_profile(s, &pid.get(), |prof| prof.name = clamped);
                                    }
                                }),
                            ),
                        ))
                        // 1. 触发方式
                        .child(section_toggle(
                            "触发方式",
                            move || {
                                let Some(prof) = read_profile() else {
                                    return "未配置触发".into();
                                };
                                let mut parts = Vec::new();
                                if prof.has_matchers() {
                                    parts.push(format!("{} 个软件", prof.matchers.len()));
                                }
                                let key_lbl = crate::shortcuts::format_key(&prof.shortcut_key);
                                if !key_lbl.is_empty() {
                                    let mode = if prof.shortcut_hold {
                                        "长按"
                                    } else {
                                        "单击"
                                    };
                                    parts.push(format!("{key_lbl}（{mode}）"));
                                }
                                if parts.is_empty() {
                                    "未配置触发".into()
                                } else {
                                    parts.join(" + ")
                                }
                            },
                            move || read_profile().is_some_and(|p| p.has_trigger()),
                            move || sec_open(0),
                            move || toggle_sec(0),
                            move || {
                                view()
                                    .gap(px(10.))
                                    .pt(px(6.))
                                    .child(
                                        view()
                                            .gap(px(6.))
                                            .child(
                                                line("按前台软件自动生效", 13., t.fg)
                                                    .tooltip(tip("可添加多个进程名（大小写不敏感）；列表自上而下匹配第一条启用的方案。")),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(popup_select(
                                                        "从运行中软件添加",
                                                        210.,
                                                        move || "从运行中软件添加…".to_owned(),
                                                        move || {
                                                            apps.get()
                                                                .into_iter()
                                                                .map(|n| (n.clone(), n))
                                                                .collect()
                                                        },
                                                        || String::new(),
                                                        move |chosen| add_matcher(&chosen),
                                                    ))
                                                    .child(
                                                        tool(
                                                            if cfg!(target_os = "macos") {
                                                                "选择应用"
                                                            } else {
                                                                "选择程序"
                                                            },
                                                            crate::scenes::FOLDER,
                                                            move || {
                                                                crate::scenes::browse_app(
                                                                    s,
                                                                    apps_err,
                                                                    move |name| add_matcher(name),
                                                                );
                                                            },
                                                        )
                                                        .border_1()
                                                        .border_color(rgb(t.line)),
                                                    )
                                                    .child(
                                                        tool(
                                                            "刷新正在运行的软件",
                                                            crate::scenes::REFRESH,
                                                            refresh_apps,
                                                        )
                                                        .border_1()
                                                        .border_color(rgb(t.line))
                                                        .disabled(move || apps_loading.get()),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        editor(
                                                            "手动输入进程名",
                                                            if cfg!(target_os = "macos") {
                                                                "输入应用名或 Bundle ID 后回车"
                                                            } else {
                                                                "输入进程名（如 Weixin.exe）后回车"
                                                            },
                                                            28.,
                                                            move || matcher_draft.get(),
                                                            move |v| matcher_draft.set(v.into()),
                                                        )
                                                        .flex_1()
                                                        .text_size(px(12.))
                                                        .on_submit(move |val: &str| {
                                                            add_matcher(val);
                                                            matcher_draft.set(String::new());
                                                        }),
                                                    )
                                                    .child(
                                                        secondary("添加", move || {
                                                            let v = matcher_draft.get_untracked();
                                                            add_matcher(&v);
                                                            matcher_draft.set(String::new());
                                                        })
                                                        .disabled(move || {
                                                            matcher_draft.with(|v| v.trim().is_empty())
                                                        }),
                                                    ),
                                            )
                                            .child(dynamic(move || {
                                                let matchers = read_profile()
                                                    .map(|p| p.matchers)
                                                    .unwrap_or_default();
                                                if matchers.is_empty() {
                                                    return view().into_element();
                                                }
                                                view()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .gap(px(6.))
                                                    .pt(px(2.))
                                                    .children(matchers.into_iter().map(move |m| {
                                                        let rm = m.clone();
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .rounded(px(4.))
                                                            .border_1()
                                                            .border_color(rgb(t.edge))
                                                            .bg(t.surface_bg())
                                                            .pl(px(8.))
                                                            .pr(px(4.))
                                                            .py(px(2.))
                                                            .child(raw_line(m, 12., t.muted))
                                                            .child(
                                                                tool("移除软件", CLOSE, move || {
                                                                    update_profile(
                                                                        s,
                                                                        &pid.get(),
                                                                        |prof| {
                                                                            prof.matchers.retain(
                                                                                |v| v != &rm,
                                                                            );
                                                                        },
                                                                    );
                                                                })
                                                                .w(px(18.))
                                                                .h(px(18.)),
                                                            )
                                                    }))
                                                    .into_element()
                                            })),
                                    )
                                    .child(
                                        view()
                                            .gap(px(4.))
                                            .child(
                                                row(
                                                    "专属快捷键",
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .child(when(
                                                            move || {
                                                                read_profile().is_some_and(
                                                                    |p| p.has_shortcut(),
                                                                )
                                                            },
                                                            move || {
                                                                let mac_caps = computed(move || {
                                                                    cfg!(target_os = "macos")
                                                                        && read_profile().is_some_and(|p| {
                                                                            crate::shortcuts::is_capslock_shortcut(
                                                                                &p.shortcut_key,
                                                                            )
                                                                        })
                                                                });
                                                                fitted_segments_with(
                                                                    &["单击", "长按"],
                                                                    move || {
                                                                        usize::from(
                                                                            read_profile().is_some_and(
                                                                                |p| p.shortcut_hold,
                                                                            ),
                                                                        )
                                                                    },
                                                                    move |i| {
                                                                        let hold = i == 1;
                                                                        if let Err(err) = s.prefs.with_untracked(|p| {
                                                                            crate::shortcuts::validate_profile_hold(
                                                                                p,
                                                                                &pid.get(),
                                                                                hold,
                                                                            )
                                                                        }) {
                                                                            s.shortcut_conflict
                                                                                .set(Some(err));
                                                                            return;
                                                                        }
                                                                        s.message.set(String::new());
                                                                        update_profile(
                                                                            s,
                                                                            &pid.get(),
                                                                            |prof| {
                                                                                prof.shortcut_hold = hold;
                                                                            },
                                                                        );
                                                                    },
                                                                    move |i| i == 1 && mac_caps.get(),
                                                                    move |i| {
                                                                        (i == 1 && mac_caps.get()).then(|| {
                                                                            "macOS 上 CapsLock 仅支持按一下开关模式".into()
                                                                        })
                                                                    },
                                                                )
                                                            },
                                                        ))
                                                        .child(crate::shortcuts::profile_recorder(
                                                            s,
                                                            shortcut_slot,
                                                            move || {
                                                                read_profile()
                                                                    .map(|p| p.shortcut_key)
                                                                    .unwrap_or_default()
                                                            },
                                                            move || {
                                                                let has_own = read_profile()
                                                                    .is_some_and(|p| {
                                                                        p.has_shortcut()
                                                                    });
                                                                let bound = s.prefs.with(|p| {
                                                                    p.profiles
                                                                        .iter()
                                                                        .filter(|v| {
                                                                            v.has_shortcut()
                                                                        })
                                                                        .count()
                                                                });
                                                                !has_own
                                                                    && bound
                                                                        >= MAX_DICTATION_SHORTCUT_PROFILES
                                                            },
                                                            move |next_key| {
                                                                let check = s.prefs.with_untracked(
                                                                    |p| {
                                                                        crate::shortcuts::validate_profile_key(
                                                                            p,
                                                                            &pid.get(),
                                                                            &next_key,
                                                                        )
                                                                    },
                                                                );
                                                                match check {
                                                                    Ok(()) => {
                                                                        s.message
                                                                            .set(String::new());
                                                                        update_profile(
                                                                            s,
                                                                            &pid.get(),
                                                                            |prof| {
                                                                                prof.shortcut_key =
                                                                                    next_key.clone();
                                                                                if cfg!(target_os = "macos")
                                                                                    && crate::shortcuts::is_capslock_shortcut(
                                                                                        &next_key,
                                                                                    )
                                                                                {
                                                                                    prof.shortcut_hold =
                                                                                        false;
                                                                                }
                                                                                if !next_key.is_empty()
                                                                                {
                                                                                    prof.enabled =
                                                                                        true;
                                                                                } else if !prof
                                                                                    .has_matchers()
                                                                                {
                                                                                    prof.enabled =
                                                                                        false;
                                                                                }
                                                                            },
                                                                        );
                                                                    }
                                                                    Err(e) => s.shortcut_conflict.set(Some(e)),
                                                                }
                                                            },
                                                        )),
                                                )
                                                .tooltip(tip("绑定后按该快捷键会直接触发本方案，优先级高于前台软件匹配。可与软件匹配同时启用。")),
                                            )
                                            .child(when(
                                                move || {
                                                    let has_own = read_profile()
                                                        .is_some_and(|p| p.has_shortcut());
                                                    let bound = s.prefs.with(|p| {
                                                        p.profiles
                                                            .iter()
                                                            .filter(|v| v.has_shortcut())
                                                            .count()
                                                    });
                                                    !has_own
                                                        && bound >= MAX_DICTATION_SHORTCUT_PROFILES
                                                },
                                                move || {
                                                    line(
                                                        format!(
                                                            "最多支持 {MAX_DICTATION_SHORTCUT_PROFILES} 条方案同时绑定专属快捷键。"
                                                        ),
                                                        11.5,
                                                        t.warn,
                                                    )
                                                },
                                            )),
                                    )
                            },
                        ))
                        // 2. 模型与隐私
                        .child(section_toggle(
                            "模型与隐私",
                            move || {
                                let n = read_profile().map_or(0, |p| model_override_count(&p));
                                if n > 0 {
                                    format!("已覆写 {n} 项")
                                } else {
                                    "全部跟随全局".into()
                                }
                            },
                            move || read_profile().is_some_and(|p| model_override_count(&p) > 0),
                            move || sec_open(1),
                            move || toggle_sec(1),
                            move || {
                                view()
                                    .gap(px(4.))
                                    .pt(px(4.))
                                    .child(row(
                                        "语音识别模型",
                                        dual_column_model_select(
                                            s,
                                            "选择方案语音识别模型",
                                            220.,
                                            move || {
                                                let cur =
                                                    read_profile().and_then(|p| p.asr_model);
                                                let installed = s.installed.get();
                                                s.prefs.with(|p| {
                                                    asr_label(p, installed, cur.as_deref())
                                                })
                                            },
                                            move || {
                                                let cur =
                                                    read_profile().and_then(|p| p.asr_model);
                                                s.prefs.with(|p| asr_brand(p, cur.as_deref()))
                                            },
                                            move || {
                                                let mut opts = vec![GroupedModelOption {
                                                    group: "默认".into(),
                                                    brand: None,
                                                    value: String::new(),
                                                    model_id: String::new(),
                                                    label: "跟随全局识别模型".into(),
                                                    price: None,
                                                    has_token_price: false,
                                                    asr_mode: None,
                                                    is_acp: false,
                                                }];
                                                let exec = s.prefs.with(|p| p.execution);
                                                let installed = s.installed.get();
                                                if exec != ExecutionMode::Cloud {
                                                    s.prefs.with(|p| {
                                                        for m in SpeechModel::ALL {
                                                            let pack = crate::packs::Pack::Speech(m);
                                                            if pack.status(installed)
                                                                != crate::engine::Model::Current
                                                                || pack.mode(p)
                                                                    == crate::application::LocalModelMode::Off
                                                            {
                                                                continue;
                                                            }
                                                            opts.push(GroupedModelOption {
                                                                group: "本地".into(),
                                                                brand: Some("local".into()),
                                                                value: m.key().into(),
                                                                model_id: m.key().into(),
                                                                label: m.title(Recognition::Dictation).into(),
                                                                price: Some("免费".into()),
                                                                has_token_price: false,
                                                                asr_mode: Some(1),
                                                                is_acp: false,
                                                            });
                                                        }
                                                        for extra in crate::packs::installed_extra_packs() {
                                                            if extra.kind() != crate::packs::ExtraPackKind::Asr
                                                                || !extra.supports_scene(Recognition::Dictation)
                                                                || extra.mode(p)
                                                                    == crate::application::LocalModelMode::Off
                                                            {
                                                                continue;
                                                            }
                                                            opts.push(GroupedModelOption {
                                                                group: "本地".into(),
                                                                brand: Some("local".into()),
                                                                value: extra.manifest.id.clone(),
                                                                model_id: extra.manifest.id.clone(),
                                                                label: extra.display_name(),
                                                                price: Some("免费".into()),
                                                                has_token_price: false,
                                                                asr_mode: Some(1),
                                                                is_acp: false,
                                                            });
                                                        }
                                                        for m in p.offered_local_builtin_asr_models(
                                                            Recognition::Dictation,
                                                        ) {
                                                            opts.push(GroupedModelOption {
                                                                group: "本地".into(),
                                                                brand: Some("local".into()),
                                                                value: m.id.clone(),
                                                                model_id: m.id.clone(),
                                                                label: m.label.clone(),
                                                                price: Some("免费".into()),
                                                                has_token_price: false,
                                                                asr_mode: Some(1),
                                                                is_acp: false,
                                                            });
                                                        }
                                                    });
                                                }
                                                if exec != ExecutionMode::Local {
                                                    s.prefs.with(|p| {
                                                        for m in p.offered_cloud_asr_models(
                                                            Recognition::Dictation,
                                                        ) {
                                                            let gname = crate::provider::provider_display_name(p, &m.provider_id);
                                                            opts.push(GroupedModelOption {
                                                                group: gname,
                                                                brand: Some(m.provider_id.clone()),
                                                                value: m.id.clone(),
                                                                model_id: m.id.clone(),
                                                                label: m.label.clone(),
                                                                price: crate::provider::asr_price(&m.id).map(|v| v.to_owned()),
                                                                has_token_price: false,
                                                                asr_mode: Some(if m.category == "file" {
                                                                    2
                                                                } else {
                                                                    1
                                                                }),
                                                                is_acp: false,
                                                            });
                                                        }
                                                        for c in p.custom_asr_choices(
                                                            Recognition::Dictation,
                                                        ) {
                                                            let matched_cp = c
                                                                .config_provider
                                                                .as_deref()
                                                                .and_then(|cid| {
                                                                    p.custom_providers
                                                                        .iter()
                                                                        .find(|cp| cp.id == cid)
                                                                });
                                                            let gname = matched_cp
                                                                .map(|cp| cp.display_name.clone())
                                                                .unwrap_or_else(|| {
                                                                    crate::provider::provider_display_name(
                                                                        p,
                                                                        &c.provider,
                                                                    )
                                                                });
                                                            let brand_val = matched_cp
                                                                .map(|cp| cp.kind.clone())
                                                                .unwrap_or_else(|| c.provider.clone());
                                                            opts.push(GroupedModelOption {
                                                                group: gname,
                                                                brand: Some(brand_val),
                                                                value: c.id.clone(),
                                                                model_id: c.model.clone(),
                                                                label: c.label.clone(),
                                                                price: crate::provider::asr_price(&c.model)
                                                                    .map(|v| v.to_owned()),
                                                                has_token_price: false,
                                                                asr_mode: Some(if c.category == "file" {
                                                                    2
                                                                } else {
                                                                    1
                                                                }),
                                                                is_acp: false,
                                                            });
                                                        }
                                                        for ext in p
                                                            .plugin_choices(Some(
                                                                Recognition::Dictation,
                                                            ))
                                                        {
                                                            let gname = if let Some(ref cred) = ext.credential_provider {
                                                                crate::provider::provider_display_name(p, cred)
                                                            } else if let Some((ref ext_id, _)) = ext.extension {
                                                                p.extensions
                                                                    .iter()
                                                                    .find(|e| &e.id == ext_id)
                                                                    .map(|e| {
                                                                        if e.display_name.trim().is_empty() {
                                                                            e.provider.clone()
                                                                        } else {
                                                                            e.display_name.clone()
                                                                        }
                                                                    })
                                                                    .unwrap_or_else(|| "插件".into())
                                                            } else {
                                                                "插件".into()
                                                            };
                                                            let brand_val = ext
                                                                .credential_provider
                                                                .clone()
                                                                .or_else(|| {
                                                                    ext.extension
                                                                        .as_ref()
                                                                        .map(|(eid, _)| format!("plugin:{eid}"))
                                                                })
                                                                .unwrap_or_else(|| "plugin".into());
                                                            opts.push(GroupedModelOption {
                                                                group: gname,
                                                                brand: Some(brand_val),
                                                                value: ext.id,
                                                                model_id: ext.model,
                                                                label: ext.label,
                                                                price: None,
                                                                has_token_price: false,
                                                                asr_mode: Some(if ext.category == "file" {
                                                                    2
                                                                } else {
                                                                    1
                                                                }),
                                                                is_acp: false,
                                                            });
                                                        }
                                                    });
                                                }
                                                opts
                                            },
                                            move || {
                                                read_profile()
                                                    .and_then(|p| p.asr_model)
                                                    .unwrap_or_default()
                                            },
                                            move |val| {
                                                update_profile(s, &pid.get(), |prof| {
                                                    prof.asr_model = (!val.is_empty()).then_some(val);
                                                });
                                            },
                                        ),
                                    ))
                                    .child(row(
                                        "智能润色模型",
                                        dual_column_model_select(
                                            s,
                                            "选择方案智能润色模型",
                                            220.,
                                            move || {
                                                let cur =
                                                    read_profile().and_then(|p| p.llm_route);
                                                let installed = s.installed.get();
                                                s.prefs.with(|p| {
                                                    llm_label(p, installed, cur.as_deref())
                                                })
                                            },
                                            move || {
                                                let cur =
                                                    read_profile().and_then(|p| p.llm_route);
                                                s.prefs.with(|p| llm_brand(p, cur.as_deref()))
                                            },
                                            move || {
                                                let mut opts = vec![GroupedModelOption {
                                                    group: "默认".into(),
                                                    brand: None,
                                                    value: String::new(),
                                                    model_id: String::new(),
                                                    label: "跟随全局智能模型".into(),
                                                    price: None,
                                                    has_token_price: false,
                                                    asr_mode: None,
                                                    is_acp: false,
                                                }];
                                                let exec = s.prefs.with(|p| p.execution);
                                                let installed = s.installed.get();
                                                if exec != ExecutionMode::Cloud {
                                                    s.prefs.with(|p| {
                                                        for tier in Polish::ALL {
                                                            let pack = crate::packs::Pack::Text(tier);
                                                            if installed.local(tier)
                                                                != crate::engine::Model::Current
                                                                || pack.mode(p)
                                                                    == crate::application::LocalModelMode::Off
                                                            {
                                                                continue;
                                                            }
                                                            opts.push(GroupedModelOption {
                                                                group: "本地".into(),
                                                                brand: Some("local".into()),
                                                                value: tier.key().into(),
                                                                model_id: tier.key().into(),
                                                                label: tier.label().into(),
                                                                price: None,
                                                                has_token_price: false,
                                                                asr_mode: None,
                                                                is_acp: false,
                                                            });
                                                        }
                                                        for extra in crate::packs::installed_extra_packs() {
                                                            if !installed.text_engine
                                                                || extra.kind()
                                                                    != crate::packs::ExtraPackKind::Polish
                                                                || extra.mode(p)
                                                                    == crate::application::LocalModelMode::Off
                                                            {
                                                                continue;
                                                            }
                                                            opts.push(GroupedModelOption {
                                                                group: "本地".into(),
                                                                brand: Some("local".into()),
                                                                value: extra.manifest.id.clone(),
                                                                model_id: extra.manifest.id.clone(),
                                                                label: extra.display_name(),
                                                                price: None,
                                                                has_token_price: false,
                                                                asr_mode: None,
                                                                is_acp: false,
                                                            });
                                                        }
                                                    });
                                                }
                                                if exec != ExecutionMode::Local {
                                                    s.prefs.with(|p| {
                                                        for svc in &p.services {
                                                            let gname = svc
                                                                .provider_id
                                                                .as_deref()
                                                                .map(|id| {
                                                                    crate::provider::provider_display_name(
                                                                        p, id,
                                                                    )
                                                                })
                                                                .unwrap_or_else(|| "其他".into());
                                                            let brand = service_brand(p, svc);
                                                            let is_acp = svc.endpoint.starts_with("acp:");
                                                            let price = if is_acp {
                                                                None
                                                            } else {
                                                                crate::provider::llm_price(
                                                                    services::service_adapter(svc),
                                                                    &svc.model,
                                                                )
                                                                .map(|v| v.to_owned())
                                                            };
                                                            opts.push(GroupedModelOption {
                                                                group: gname,
                                                                brand,
                                                                value: svc.id.clone(),
                                                                model_id: svc.model.clone(),
                                                                label: svc.title(),
                                                                has_token_price: price.is_some(),
                                                                price,
                                                                asr_mode: None,
                                                                is_acp,
                                                            });
                                                        }
                                                    });
                                                }
                                                opts
                                            },
                                            move || {
                                                read_profile()
                                                    .and_then(|p| p.llm_route)
                                                    .unwrap_or_default()
                                            },
                                            move |val| {
                                                let next_route = (!val.is_empty()).then_some(val);
                                                let notice = s.prefs.with_untracked(|p| {
                                                    let prof = p.profiles.iter().find(|v| v.id == pid.get())?;
                                                    let effective_ctx = prof.screen_context.unwrap_or_else(|| p.context_enabled());
                                                    if !effective_ctx || p.context_online_notice_dismissed {
                                                        return None;
                                                    }
                                                    let online_label = match next_route.as_deref() {
                                                        Some(r) if is_local_polish_route(r) => None,
                                                        Some(r) => p.services.iter().find(|v| v.id == r).map(|v| v.title()),
                                                        None => p.dictation_service().map(|v| v.title()),
                                                    }?;
                                                    Some(crate::context_panel::PendingScreenNotice::ProfileOnlineSwitch {
                                                        profile_id: pid.get(),
                                                        route_value: next_route.clone(),
                                                        model_label: online_label,
                                                        target_context: None,
                                                    })
                                                });
                                                if let Some(pending) = notice
                                                    && crate::context_panel::request_online_switch_notice(s, pending)
                                                {
                                                    return;
                                                }
                                                update_profile(s, &pid.get(), |prof| {
                                                    if prof.llm_route != next_route {
                                                        prof.screen_context_approved_service = None;
                                                    }
                                                    prof.llm_route = next_route;
                                                });
                                            },
                                        ),
                                    ))
                                    .child(when(
                                        move || {
                                            s.prefs.with(|p| {
                                                if p.execution == ExecutionMode::Cloud {
                                                    return false;
                                                }
                                                let Some(route) = p
                                                    .profiles
                                                    .iter()
                                                    .find(|v| v.id == pid.get())
                                                    .and_then(|v| v.llm_route.as_deref())
                                                else {
                                                    return false;
                                                };
                                                if p.dictation_service().is_some() {
                                                    return false;
                                                }
                                                let global_extra = p
                                                    .selection
                                                    .extra_local_polish
                                                    .get(crate::services::DICTATION_POLISH)
                                                    .map(String::as_str);
                                                if let Some(tier) = Polish::from_key(route) {
                                                    global_extra.is_some()
                                                        || tier != p.selection.local_polish
                                                } else if crate::packs::find_installed_extra_pack(route)
                                                    .is_some_and(|e| {
                                                        e.kind() == crate::packs::ExtraPackKind::Polish
                                                    })
                                                {
                                                    global_extra != Some(route)
                                                } else {
                                                    false
                                                }
                                            })
                                        },
                                        move || {
                                            line(
                                                "与全局本地整理模型档位不同，触发该方案时会在说话期间自动切换加载。",
                                                12.,
                                                t.warn,
                                            )
                                            .pb(px(6.))
                                        },
                                    ))
                                    .child(
                                        row(
                                            "软件屏幕上下文",
                                            tri_tabs(
                                                move || {
                                                    read_profile().and_then(|p| p.screen_context)
                                                },
                                                move |v| {
                                                    let notice = s.prefs.with_untracked(|p| {
                                                        let prof = p.profiles.iter().find(|item| item.id == pid.get())?;
                                                        let prev_ctx = prof.screen_context.unwrap_or_else(|| p.context_enabled());
                                                        let next_ctx = v.unwrap_or_else(|| p.context_enabled());
                                                        if prev_ctx || !next_ctx || p.context_online_notice_dismissed {
                                                            return None;
                                                        }
                                                        let online_label = match prof.llm_route.as_deref() {
                                                            Some(r) if is_local_polish_route(r) => None,
                                                            Some(r) => p.services.iter().find(|svc| svc.id == r).map(|svc| svc.title()),
                                                            None => p.dictation_service().map(|svc| svc.title()),
                                                        }?;
                                                        Some(crate::context_panel::PendingScreenNotice::ProfileOnlineSwitch {
                                                            profile_id: pid.get(),
                                                            route_value: prof.llm_route.clone(),
                                                            model_label: online_label,
                                                            target_context: Some(v),
                                                        })
                                                    });
                                                    if let Some(pending) = notice
                                                        && crate::context_panel::request_online_switch_notice(s, pending)
                                                    {
                                                        return;
                                                    }
                                                    update_profile(s, &pid.get(), |prof| {
                                                        prof.screen_context = v;
                                                    });
                                                },
                                            ),
                                        )
                                        .tooltip(tip("私密场景建议设为关闭；本地润色时可按方案开启读屏，在线润色仍遵守全局在线读屏授权与敏感密码框保护。")),
                                    )
                                    .child(when(
                                        move || {
                                            read_profile()
                                                .is_none_or(|p| p.screen_context != Some(false))
                                        },
                                        move || {
                                            row(
                                                "屏幕内容脱敏",
                                                tri_tabs(
                                                    move || {
                                                        read_profile().and_then(|p| p.redaction)
                                                    },
                                                    move |v| {
                                                        update_profile(s, &pid.get(), |prof| {
                                                            prof.redaction = v;
                                                        });
                                                    },
                                                ),
                                            )
                                        },
                                    ))
                                    .child(
                                        view()
                                            .gap(px(6.))
                                            .py(px(6.))
                                            .child(
                                                line("补充背景与术语说明", 13., t.fg).tooltip(
                                                    tip(format!(
                                                        "可选短文本（最多 {MAX_PROFILE_CONTEXT_NOTE_CHARS} 字），自动拼入本次上下文供模型参考。"
                                                    )),
                                                ),
                                            )
                                            .child(
                                                editor(
                                                    "补充背景与术语说明",
                                                    "例如：当前为正式邮件沟通，保留项目专有名词缩写…",
                                                    58.,
                                                    move || note_draft.get(),
                                                    move |v| note_draft.set(v.into()),
                                                )
                                                .on_blur(move || {
                                                    let clamped: String = note_draft
                                                        .get_untracked()
                                                        .trim()
                                                        .chars()
                                                        .take(MAX_PROFILE_CONTEXT_NOTE_CHARS)
                                                        .collect();
                                                    note_draft.set(clamped.clone());
                                                    update_profile(s, &pid.get(), |prof| {
                                                        prof.context_note = (!clamped.is_empty())
                                                            .then_some(clamped);
                                                    });
                                                }),
                                            ),
                                    )
                            },
                        ))
                        // 3. 整理与输出
                        .child(section_toggle(
                            "整理与输出",
                            move || {
                                let n = read_profile().map_or(0, |p| output_override_count(&p));
                                if n > 0 {
                                    format!("已覆写 {n} 项")
                                } else {
                                    "全部跟随全局".into()
                                }
                            },
                            move || read_profile().is_some_and(|p| output_override_count(&p) > 0),
                            move || sec_open(2),
                            move || toggle_sec(2),
                            move || {
                                view()
                                    .gap(px(4.))
                                    .pt(px(4.))
                                    .child(row(
                                        "处理模式",
                                        popup_select(
                                            "选择方案处理模式",
                                            220.,
                                            move || {
                                                read_profile()
                                                    .map_or(ProfileProcessingMode::Inherit, |p| {
                                                        p.processing_mode
                                                    })
                                                    .label()
                                                    .to_owned()
                                            },
                                            move || {
                                                ProfileProcessingMode::ALL
                                                    .into_iter()
                                                    .map(|m| {
                                                        (
                                                            format!("{m:?}"),
                                                            m.label().to_owned(),
                                                        )
                                                    })
                                                    .collect()
                                            },
                                            move || {
                                                format!(
                                                    "{:?}",
                                                    read_profile().map_or(
                                                        ProfileProcessingMode::Inherit,
                                                        |p| p.processing_mode
                                                    )
                                                )
                                            },
                                            move |val| {
                                                let mode = ProfileProcessingMode::ALL
                                                    .into_iter()
                                                    .find(|m| format!("{m:?}") == val)
                                                    .unwrap_or(ProfileProcessingMode::Inherit);
                                                update_profile(s, &pid.get(), |prof| {
                                                    prof.processing_mode = mode;
                                                });
                                            },
                                        ),
                                    ))
                                    .child(when(
                                        move || {
                                            read_profile()
                                                .is_none_or(|p| !p.processing_mode.skips_smart())
                                        },
                                        move || {
                                            view()
                                                .child(row(
                                                    "整理程度",
                                                    fitted_segments(
                                                        &["跟随全局", "轻", "中", "高"],
                                                        move || {
                                                            match read_profile()
                                                                .and_then(|p| p.polish_level)
                                                            {
                                                                None => 0,
                                                                Some(1) => 1,
                                                                Some(0) => 2,
                                                                Some(_) => 3,
                                                            }
                                                        },
                                                        move |i| {
                                                            update_profile(
                                                                s,
                                                                &pid.get(),
                                                                |prof| {
                                                                    prof.polish_level = match i {
                                                                        1 => Some(1),
                                                                        2 => Some(0),
                                                                        3 => Some(2),
                                                                        _ => None,
                                                                    };
                                                                },
                                                            );
                                                        },
                                                    )
                                                    .max_w(relative(0.74)),
                                                ))
                                                .child(
                                                    view()
                                                        .child(row(
                                                            "提示词模板",
                                                            popup_select(
                                                                "选择提示词模板",
                                                                220.,
                                                                move || {
                                                                    let tid = read_profile()
                                                                        .and_then(|p| {
                                                                            p.smart_template_id
                                                                        });
                                                                    match tid {
                                                                        None => {
                                                                            "跟随全局模板".into()
                                                                        }
                                                                        Some(id) => s.prefs.with(
                                                                            |p| {
                                                                                p.polish_templates
                                                                                    .items
                                                                                    .iter()
                                                                                    .find(|t| {
                                                                                        t.id == id
                                                                                    })
                                                                                    .map_or_else(
                                                                                        || id.clone(),
                                                                                        |t| {
                                                                                            t.label()
                                                                                                .to_owned()
                                                                                        },
                                                                                    )
                                                                            },
                                                                        ),
                                                                    }
                                                                },
                                                                move || {
                                                                    let mut opts = vec![(
                                                                        String::new(),
                                                                        "跟随全局模板".into(),
                                                                    )];
                                                                    s.prefs.with(|p| {
                                                                        for tpl in
                                                                            &p.polish_templates.items
                                                                        {
                                                                            opts.push((
                                                                                tpl.id.clone(),
                                                                                tpl.label()
                                                                                    .to_owned(),
                                                                            ));
                                                                        }
                                                                    });
                                                                    opts
                                                                },
                                                                move || {
                                                                    read_profile()
                                                                        .and_then(|p| {
                                                                            p.smart_template_id
                                                                        })
                                                                        .unwrap_or_default()
                                                                },
                                                                move |val| {
                                                                    update_profile(
                                                                        s,
                                                                        &pid.get(),
                                                                        |prof| {
                                                                            prof.smart_template_id =
                                                                                (!val.is_empty())
                                                                                    .then_some(val);
                                                                        },
                                                                    );
                                                                },
                                                            ),
                                                        ))
                                                        .child(when(
                                                            move || {
                                                                let Some(prof) = read_profile()
                                                                else {
                                                                    return false;
                                                                };
                                                                let uses_local = match prof
                                                                    .llm_route
                                                                    .as_deref()
                                                                {
                                                                    Some(r) => {
                                                                        is_local_polish_route(r)
                                                                    }
                                                                    None => s.prefs.with(|p| {
                                                                        p.dictation_route().is_none()
                                                                    }),
                                                                };
                                                                if !uses_local {
                                                                    return false;
                                                                }
                                                                s.prefs.with(|p| {
                                                                    let tpl = prof
                                                                        .smart_template_id
                                                                        .as_deref()
                                                                        .and_then(|id| {
                                                                            p.polish_templates
                                                                                .items
                                                                                .iter()
                                                                                .find(|t| t.id == id)
                                                                        })
                                                                        .unwrap_or_else(|| {
                                                                            p.polish_templates
                                                                                .current()
                                                                        });
                                                                    !crate::polish::local(tpl)
                                                                })
                                                            },
                                                            move || {
                                                                line(
                                                                    "本地 SayIt-Polish 模型仅支持内置润色模板；使用该模板请在「模型与隐私」中切为云端大模型。",
                                                                    11.5,
                                                                    t.err,
                                                                )
                                                            },
                                                        )),
                                                )
                                                .child(row(
                                                    "智能处理时机",
                                                    popup_select(
                                                        "选择智能处理时机",
                                                        220.,
                                                        move || {
                                                            match read_profile()
                                                                .and_then(|p| p.polish_min_chars)
                                                            {
                                                                None => {
                                                                    let g = s.prefs.with(|p| {
                                                                        p.polish_min_chars
                                                                    });
                                                                    if g == 0 {
                                                                        "跟随全局（每次语音输入）"
                                                                            .into()
                                                                    } else {
                                                                        format!(
                                                                            "跟随全局（达到 {g} 字符）"
                                                                        )
                                                                    }
                                                                }
                                                                Some(0) => "每次语音输入".into(),
                                                                Some(_) => "达到指定长度".into(),
                                                            }
                                                        },
                                                        move || {
                                                            let g = s
                                                                .prefs
                                                                .with(|p| p.polish_min_chars);
                                                            let inherit = if g == 0 {
                                                                "跟随全局（每次语音输入）".into()
                                                            } else {
                                                                format!(
                                                                    "跟随全局（达到 {g} 字符）"
                                                                )
                                                            };
                                                            vec![
                                                                ("inherit".into(), inherit),
                                                                (
                                                                    "always".into(),
                                                                    "每次语音输入".into(),
                                                                ),
                                                                (
                                                                    "minimum".into(),
                                                                    "达到指定长度".into(),
                                                                ),
                                                            ]
                                                        },
                                                        move || {
                                                            match read_profile()
                                                                .and_then(|p| p.polish_min_chars)
                                                            {
                                                                None => "inherit".into(),
                                                                Some(0) => "always".into(),
                                                                Some(_) => "minimum".into(),
                                                            }
                                                        },
                                                        move |mode| {
                                                            let fallback = s
                                                                .prefs
                                                                .with_untracked(|p| {
                                                                    p.polish_min_chars
                                                                });
                                                            update_profile(
                                                                s,
                                                                &pid.get(),
                                                                |prof| {
                                                                    prof.polish_min_chars =
                                                                        match mode.as_str() {
                                                                            "always" => Some(0),
                                                                            "minimum" => Some(
                                                                                prof.polish_min_chars
                                                                                    .filter(|&n| n > 0)
                                                                                    .or_else(|| {
                                                                                        (fallback > 0)
                                                                                            .then_some(fallback)
                                                                                    })
                                                                                    .unwrap_or(
                                                                                        Preferences::DEFAULT_POLISH_MIN,
                                                                                    ),
                                                                            ),
                                                                            _ => None,
                                                                        };
                                                                },
                                                            );
                                                        },
                                                    ),
                                                ))
                                                .child(when(
                                                    move || {
                                                        read_profile()
                                                            .and_then(|p| p.polish_min_chars)
                                                            .is_some_and(|n| n > 0)
                                                    },
                                                    move || {
                                                        row(
                                                            "最少文本长度",
                                                            number_input(
                                                                "方案最少文本长度",
                                                                (
                                                                    1,
                                                                    Preferences::MAX_POLISH_MIN,
                                                                    10,
                                                                ),
                                                                move || {
                                                                    read_profile()
                                                                        .and_then(|p| {
                                                                            p.polish_min_chars
                                                                        })
                                                                        .filter(|&n| n > 0)
                                                                        .unwrap_or(
                                                                            Preferences::DEFAULT_POLISH_MIN,
                                                                        )
                                                                },
                                                                move |n| {
                                                                    update_profile(
                                                                        s,
                                                                        &pid.get(),
                                                                        |prof| {
                                                                            prof.polish_min_chars =
                                                                                Some(n);
                                                                        },
                                                                    );
                                                                },
                                                            ),
                                                        )
                                                    },
                                                ))
                                                .child(row(
                                                    "自动识别意图",
                                                    tri_tabs(
                                                        move || {
                                                            read_profile()
                                                                .and_then(|p| p.auto_intent)
                                                        },
                                                        move |v| {
                                                            update_profile(
                                                                s,
                                                                &pid.get(),
                                                                |prof| prof.auto_intent = v,
                                                            );
                                                        },
                                                    ),
                                                ))
                                        },
                                    ))
                                    .child(row(
                                        "文字输入方式",
                                        fitted_segments(
                                            &["跟随全局", "粘贴", "逐字"],
                                            move || {
                                                match read_profile()
                                                    .and_then(|p| p.inject_paste)
                                                {
                                                    None => 0,
                                                    Some(true) => 1,
                                                    Some(false) => 2,
                                                }
                                            },
                                            move |i| {
                                                update_profile(s, &pid.get(), |prof| {
                                                    prof.inject_paste = match i {
                                                        1 => Some(true),
                                                        2 => Some(false),
                                                        _ => None,
                                                    };
                                                });
                                            },
                                        )
                                        .max_w(relative(0.74)),
                                    ))
                            },
                        )),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
}

pub fn delete_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || {
        s.pending_delete_profile.set(None);
        s.modal.set(None);
    };
    let (id, name) = s
        .pending_delete_profile
        .get_untracked()
        .unwrap_or_else(|| (String::new(), "未命名方案".into()));
    let id_del = stored(id);
    view()
        .child(
            view().px(px(20.)).py(px(16.)).child(
                line(format!("确定删除听写方案“{name}”吗？此操作不可撤销。"), 13.5, t.subtle)
                    .line_height(nsh_core::LineHeight::Multiple(1.6)),
            ),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    danger_hover_button("删除", move || {
                        let target = id_del.get();
                        s.prefs.update(|p| p.profiles.retain(|v| v.id != target));
                        close();
                    })
                    .h(px(26.)),
                )
                .child(cancel_primary_button("取消", !s.preview, close).h(px(26.))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{LocalModelMode, Service};
    use crate::context::Permission;
    use crate::engine::{Model, Models};

    fn make_service(id: &str) -> Service {
        Service {
            id: id.into(),
            provider_id: Some("deepseek".into()),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            model: "deepseek-chat".into(),
            ..Default::default()
        }
    }

    #[test]
    fn asr_and_llm_labels_mark_unavailable_for_mode_install_and_off_states() {
        let mut p = Preferences::default();
        p.execution = ExecutionMode::Custom;
        p.services.push(make_service("svc-1"));

        let mut installed = Models {
            speech: [false; SpeechModel::ALL.len()],
            punctuation: false,
            polish: [Model::Missing; 3],
            text_engine: true,
        };
        installed.speech[SpeechModel::SenseVoice as usize] = true;
        installed.polish[Polish::Balanced as usize] = Model::Current;

        assert_eq!(
            asr_label(&p, installed, Some(SpeechModel::SenseVoice.key())),
            SpeechModel::SenseVoice.title(Recognition::Dictation)
        );
        assert_eq!(
            llm_label(&p, installed, Some(Polish::Balanced.key())),
            Polish::Balanced.label()
        );
        assert_eq!(llm_label(&p, installed, Some("svc-1")), p.services[0].title());

        // 切到纯云端后本地 ASR / LLM 标为不可用
        p.execution = ExecutionMode::Cloud;
        assert!(asr_label(&p, installed, Some(SpeechModel::SenseVoice.key())).ends_with("（不可用）"));
        assert!(llm_label(&p, installed, Some(Polish::Balanced.key())).ends_with("（不可用）"));

        // 切回自定义但设为停用或模型损坏/未安装时标为不可用
        p.execution = ExecutionMode::Custom;
        p.local_model_modes.insert(
            crate::packs::Pack::Speech(SpeechModel::SenseVoice)
                .manifest()
                .id
                .clone(),
            LocalModelMode::Off,
        );
        assert!(asr_label(&p, installed, Some(SpeechModel::SenseVoice.key())).ends_with("（不可用）"));
        installed.polish[Polish::Balanced as usize] = Model::Legacy;
        assert!(llm_label(&p, installed, Some(Polish::Balanced.key())).ends_with("（不可用）"));

        // 纯本地模式下在线服务标为不可用
        p.execution = ExecutionMode::Local;
        assert!(llm_label(&p, installed, Some("svc-1")).ends_with("（不可用）"));
    }

    #[test]
    fn preset_with_screen_context_requires_online_notice_until_authorized() {
        let mut p = Preferences::default();
        p.execution = ExecutionMode::Cloud;
        let svc = make_service("svc-online");
        p.services.push(svc.clone());
        p.selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), svc.id.clone());

        let mut formal = Profile::preset_formal_writing();
        formal.id = "formal-1".into();

        // 在线模式且未获全局在线读屏授权时必须弹出隐私确认
        let pending = pending_online_notice_for_new_profile(&p, &formal);
        assert!(matches!(
            pending,
            Some(crate::context_panel::PendingScreenNotice::ProfileOnlineSwitch {
                profile_id,
                target_context: Some(Some(true)),
                ..
            }) if profile_id == "formal-1"
        ));

        // 全局已授权在线读屏或已勾选不再提醒时不再拦截
        p.read_context = Permission::Online(svc);
        assert!(pending_online_notice_for_new_profile(&p, &formal).is_none());
        p.read_context = Permission::Off;
        p.context_online_notice_dismissed = true;
        assert!(pending_online_notice_for_new_profile(&p, &formal).is_none());
    }
}
