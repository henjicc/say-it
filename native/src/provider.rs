use super::*;
use engine::cloud::{self, PROVIDERS};
use nsh_core::overlay::{Align, Placement};
use std::collections::HashMap;
use std::sync::LazyLock;

pub const FIRST: usize = 4;
pub const CUSTOM_TAB: usize = crate::plugins::TAB + 1;
pub const CUSTOM_DIALOG: (Page, usize) = (Page::Models, 100);
pub const REMOVE_DIALOG: (Page, usize) = (Page::Models, 101);
pub const LLM_PICKER_DIALOG: (Page, usize) = (Page::Models, 102);

pub fn provider(tab: usize) -> Option<(&'static str, &'static str)> {
    PROVIDERS.get(tab.checked_sub(FIRST)?).copied()
}

pub(crate) fn tab_for(id: &str) -> Option<usize> {
    PROVIDERS
        .iter()
        .position(|(pid, _)| *pid == id)
        .map(|i| FIRST + i)
}

pub(crate) fn key_url_for(id: &str) -> Option<&'static str> {
    match id {
        "bailian" => Some("https://bailian.console.aliyun.com/cn-beijing?tab=globalset#/efm/api_key"),
        "volcengine" => Some("https://console.volcengine.com/speech/new/setting/apikeys"),
        "volcengine:arkApiKey" => Some("https://console.volcengine.com/ark/apiKey"),
        "siliconflow" => Some("https://cloud.siliconflow.cn/account/ak"),
        "llm-groq" => Some("https://console.groq.com/keys"),
        "llm-gemini" => Some("https://aistudio.google.com/app/apikey"),
        "llm-bigmodel" => Some("https://open.bigmodel.cn/usercenter/apikeys"),
        "llm-deepseek" => Some("https://platform.deepseek.com/api_keys"),
        "llm-mimo" => Some("https://platform.xiaomimimo.com/"),
        "llm-minimax" => Some("https://platform.minimaxi.com/console/access?tab=api-keys"),
        "openai" => Some("https://platform.openai.com/api-keys"),
        "anthropic" => Some("https://platform.claude.com/settings/keys"),
        "kimi" | "llm-kimi" => Some("https://platform.kimi.com/console/api-keys"),
        "ppio" => Some("https://ppio.com/settings/key-management"),
        "open_router" => Some("https://openrouter.ai/settings/keys"),
        _ => None,
    }
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecommendedLlm {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub shown_by_default: Option<bool>,
}

#[derive(serde::Deserialize)]
struct RecommendedCatalog {
    adapters: HashMap<String, Vec<RecommendedLlm>>,
}

static RECOMMENDED: LazyLock<HashMap<String, Vec<RecommendedLlm>>> = LazyLock::new(|| {
    let catalog: RecommendedCatalog =
        serde_json::from_str(include_str!("../../shared/llm-recommended-models.json"))
            .expect("推荐大模型目录无效");
    catalog.adapters
});

#[derive(Default, serde::Deserialize)]
struct PricingCatalog {
    #[serde(default)]
    asr: HashMap<String, String>,
    #[serde(default)]
    translation: HashMap<String, String>,
    #[serde(default)]
    llm: HashMap<String, HashMap<String, String>>,
}

static PRICING: LazyLock<PricingCatalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/pricing.json")))
        .expect("SDK 参考定价无效")
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LlmModelLimits {
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
}

static LLM_LIMITS: LazyLock<HashMap<String, LlmModelLimits>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/llm-limits.json")))
        .expect("SDK 模型上下文目录无效")
});

/// 与 `@henjicc/ai-sdk/llm` 的 `normalizeCatalogModelId` 对齐：去掉厂商前缀、`:tier`、`-latest` 与日期快照后缀。
pub(crate) fn normalize_llm_catalog_id(model_id: &str) -> String {
    let trimmed = model_id.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_vendor = trimmed
        .rsplit_once('/')
        .map_or(trimmed.as_str(), |(_, tail)| tail);
    let without_tier = without_vendor.split(':').next().unwrap_or(without_vendor);
    let without_latest = without_tier.strip_suffix("-latest").unwrap_or(without_tier);
    if let Some((stem, suffix)) = without_latest.rsplit_once('-') {
        let is_ymd = suffix.len() == 6 || suffix.len() == 8;
        if is_ymd && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return stem.to_owned();
        }
        // 处理 -YYYY-MM-DD（分三段拆）
        let parts: Vec<&str> = without_latest.rsplitn(4, '-').collect();
        if parts.len() == 4
            && parts[0].len() == 2
            && parts[1].len() == 2
            && parts[2].len() == 4
            && parts[0..3]
                .iter()
                .all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        {
            return parts[3].to_owned();
        }
    }
    without_latest.to_owned()
}

pub(crate) fn llm_model_limits(model_id: &str) -> Option<LlmModelLimits> {
    let key = normalize_llm_catalog_id(model_id);
    if key.is_empty() {
        return None;
    }
    LLM_LIMITS.get(&key).copied()
}

pub(crate) fn recommended_llm_models(adapter: &str) -> &'static [RecommendedLlm] {
    RECOMMENDED
        .get(adapter)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub(crate) fn asr_price(model_id: &str) -> Option<&'static str> {
    if model_id == engine::cloud::APPLE_SPEECH_MODEL_ID {
        return Some("免费");
    }
    PRICING.asr.get(model_id).map(String::as_str)
}

pub(crate) fn translation_price(model_id: &str) -> Option<&'static str> {
    PRICING.translation.get(model_id).map(String::as_str)
}

pub(crate) fn llm_price(adapter: &str, model_id: &str) -> Option<&'static str> {
    PRICING
        .llm
        .get(adapter)
        .and_then(|map| map.get(model_id))
        .map(String::as_str)
}

/// 更新供应商密钥后的偏好联动：写入 `asr_keys`，百炼换 Key 时清理旧词表 ID 与空间绑定，并同步大模型路由。
pub(crate) fn apply_secret_saved(next: &mut application::Preferences, owner: &str) {
    next.asr_keys.insert(owner.to_owned());
    next.hidden_builtin_providers.retain(|id| id != owner);
    next.models_attempted_at.remove(owner);
    if let Some((provider_id, _)) = owner.split_once(':') {
        next.models_attempted_at.remove(provider_id);
    }
    if next.is_bailian_provider(owner) {
        next.clear_bailian_vocab_binding_for(owner);
    }
    next.sync_provider_services();
}

pub(crate) fn secret_field(
    s: Studio,
    label: impl Into<String>,
    owner: String,
    account: impl Fn() -> String + Copy + 'static,
    key_url: Option<&'static str>,
) -> View {
    let label_str: String = label.into();
    let label_for_placeholder = label_str.clone();
    let label_for_editor = label_str.clone();
    let id = stored(owner);
    let t = theme();
    let draft = signal(zeroize::Zeroizing::new(String::new()));
    let generation = signal(0u64);
    let visible = signal(false);
    let field = element_ref();
    let saved = move || s.prefs.with(|p| p.asr_keys.contains(&id.get()));
    let commit = move || {
        let key = draft.get_untracked();
        if key.trim().is_empty() {
            return;
        }
        generation.update(|n| *n += 1);
        let mut next = s.prefs.get_untracked();
        apply_secret_saved(&mut next, &id.get());
        match services::save_credential(s, next, &account(), key.trim()) {
            Ok(()) => {
                draft.set(zeroize::Zeroizing::new(String::new()));
                visible.set(false);
            }
            Err(e) => s.message.set(e),
        }
    };
    view()
        .flex_row()
        .min_h(px(42.))
        .items_center()
        .gap(px(8.))
        .child(line(label_str, 13.5, t.fg))
        .when_some(key_url, |v, link| {
            v.child(
                action("获取密钥", move || {
                    s.spawn_app(async move {
                        if !nsh_core::element::open_url(link).await {
                            let _ = s.message.try_set("无法打开密钥页面".into());
                        }
                    });
                })
                .px(px(4.))
                .gap(px(4.))
                .child(line("获取密钥", 12., t.accent))
                .child(glyph(EXTERNAL_LINK, t.accent, 12.)),
            )
        })
        .child(view().flex_1())
        .child({
            let container = element_ref();
            let commit_focus_out = commit.clone();
            container.on_focus_out(move || {
                commit_focus_out();
                visible.set(false);
            });
            view()
                .element_ref(&container)
                .relative()
                .justify_center()
                .min_w(px(110.))
                .w(px(256.))
                .max_w(relative(0.56))
                .child(
                    editor(
                        &label_for_editor,
                        move || {
                            if saved() {
                                "••••••••••••••••".to_owned()
                            } else {
                                format!("粘贴 {label_for_placeholder}")
                            }
                        },
                        32.,
                        move || draft.with(|v| v.as_str().to_owned()),
                        move |v| {
                            draft.set(zeroize::Zeroizing::new(v.to_owned()));
                            if v.is_empty() {
                                visible.set(false);
                            }
                            generation.update(|n| *n += 1);
                            let token = generation.get_untracked();
                            spawn(async move {
                                timer(std::time::Duration::from_millis(500)).await;
                                if generation.try_get() == Some(token) {
                                    commit()
                                }
                            });
                        },
                    )
                    .element_ref(&field)
                    .masked(move || !visible.get())
                    .readonly(move || s.mode_locked())
                    .pr(px(40.))
                    .text_size(px(13.)),
                )
                .child(
                    tool(
                        "显示或隐藏密钥",
                        "M2 12Q6 4 12 4T22 12Q18 20 12 20T2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
                        move || {
                            if draft.with_untracked(|v| v.is_empty()) {
                                return;
                            }
                            visible.update(|b| *b = !*b);
                            field.focus();
                        },
                    )
                    .accessibility_state(move || AccessibilityState {
                        disabled: draft.with(|v| v.is_empty()),
                        pressed: Some(if visible.get() {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }),
                        ..Default::default()
                    })
                    .disabled(move || draft.with(|v| v.is_empty()))
                    .absolute()
                    .right(px(5.)),
                )
        })
}

pub(crate) fn api_key(
    s: Studio,
    owner: String,
    account: String,
    builtin: Option<&'static str>,
) -> View {
    let acc = stored(account);
    secret_field(
        s,
        "API Key",
        owner,
        move || acc.get(),
        builtin.and_then(key_url_for),
    )
}

pub(crate) fn config_field(
    s: Studio,
    provider_key: String,
    field_key: String,
    label: String,
    field_type: String,
    placeholder: String,
) -> View {
    let pk = stored(provider_key);
    let fk = stored(field_key);
    if field_type == "boolean" {
        let checked = move || {
            s.prefs.with(|p| {
                p.provider_config
                    .get(&pk.get())
                    .and_then(|m| m.get(&fk.get()))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            })
        };
        return row(
            &label,
            switch(&label, checked, move || {
                let next = !untracked(checked);
                s.prefs.update(|p| {
                    p.provider_config
                        .entry(pk.get())
                        .or_default()
                        .insert(fk.get(), serde_json::Value::Bool(next));
                });
            })
            .disabled(move || s.mode_locked()),
        );
    }

    let is_number = field_type == "number";
    let saved_val = computed(move || {
        s.prefs.with(|p| {
            p.provider_config
                .get(&pk.get())
                .and_then(|m| m.get(&fk.get()))
                .map(|v| match v {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Number(n) => n.to_string(),
                    other => other.to_string(),
                })
                .unwrap_or_default()
        })
    });
    let draft = signal(saved_val.get_untracked());
    effect(move || {
        draft.set(saved_val.get());
    });
    let commit = move || {
        let raw = draft.get_untracked();
        let trimmed = raw.trim().to_owned();
        if trimmed == saved_val.get_untracked() {
            return;
        }
        let is_bailian_ws = fk.get() == "workspaceId"
            && s.prefs.with_untracked(|p| p.is_bailian_provider(&pk.get()));
        if trimmed.is_empty() {
            s.prefs.update(|p| {
                let pid = pk.get();
                if let Some(map) = p.provider_config.get_mut(&pid) {
                    map.remove(&fk.get());
                }
                if is_bailian_ws {
                    p.clear_bailian_vocab_binding_for(&pid);
                    if pid == "bailian" {
                        p.revoke_vision_consent_for_bailian_workspace();
                    }
                }
            });
            if is_bailian_ws {
                crate::lexicon_panel::invalidate_binding(s, false);
            }
            return;
        }
        if is_number {
            match trimmed.parse::<f64>() {
                Ok(n) if n.is_finite() => {
                    s.prefs.update(|p| {
                        p.provider_config
                            .entry(pk.get())
                            .or_default()
                            .insert(fk.get(), serde_json::json!(n));
                    });
                }
                _ => {
                    s.message.set("请输入有效数字".into());
                    draft.set(saved_val.get_untracked());
                }
            }
        } else {
            s.prefs.update(|p| {
                let pid = pk.get();
                p.provider_config
                    .entry(pid.clone())
                    .or_default()
                    .insert(fk.get(), serde_json::Value::String(trimmed));
                if is_bailian_ws {
                    p.clear_bailian_vocab_binding_for(&pid);
                    if pid == "bailian" {
                        p.revoke_vision_consent_for_bailian_workspace();
                    }
                }
            });
            if is_bailian_ws {
                crate::lexicon_panel::invalidate_binding(s, false);
            }
        }
    };
    let label_for_editor = label.clone();
    row(
        &label,
        editor(
            &label_for_editor,
            placeholder,
            32.,
            move || draft.get(),
            move |v| draft.set(v.to_owned()),
        )
        .w(px(256.))
        .max_w(relative(0.56))
        .text_size(px(13.))
        .readonly(move || s.mode_locked())
        .on_blur(commit)
        .on_submit(move |_: &str| commit()),
    )
}

fn matches_query(q: &str, a: &str, b: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || a.to_lowercase().contains(&q) || b.to_lowercase().contains(&q)
}

fn price_badge(price: Option<&'static str>) -> View {
    let t = theme();
    match price {
        Some(text) => view().child(line(text, 12., t.subtle)),
        None => view(),
    }
}

fn mode_badge(realtime: bool) -> View {
    let t = theme();
    view()
        .border_1()
        .border_color(rgb(t.line))
        .rounded(px(4.))
        .px(px(6.))
        .py(px(1.5))
        .child(line(
            if realtime { "实时" } else { "非实时" },
            11.,
            t.subtle,
        ))
}

fn model_row(
    s: Studio,
    m: &'static cloud::registry::ModelInfo,
    allow_undo: impl Fn() -> bool + Copy + 'static,
) -> View {
    let t = theme();
    let disabled =
        move || s.mode_locked() || !s.prefs.with(|p| p.asr_keys.contains(&m.provider_id));
    let price = asr_price(&m.id);
    view()
        .flex_row()
        .items_center()
        .min_h(px(42.))
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(6.))
        .hover(move |v| v.bg(t.hover_bg()))
        .opacity(move || if disabled() { 0.5_f32 } else { 1. })
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    line(&m.label, 13.5, t.fg)
                        .truncate()
                        .tooltip(tip(&m.label)),
                )
                .when(m.label != m.id, |v| {
                    v.child(
                        text(m.id.clone())
                            .font_family(MONO_FONT)
                            .text_size(px(11.))
                            .text_color(rgb(t.faint))
                            .truncate(),
                    )
                }),
        )
        .when(price.is_some(), |v| v.child(price_badge(price)))
        .child(mode_badge(m.category == "realtime"))
        .child(
            switch(
                &m.label,
                move || s.prefs.with(|p| p.visible_asr(m)),
                move || {
                    if !untracked(disabled) {
                        let next = !s.prefs.with_untracked(|p| p.visible_asr(m));
                        s.prefs.update(|p| {
                            p.asr_visibility.insert(m.id.clone(), next);
                        });
                        if !next && untracked(allow_undo) {
                            let undo_key = m.id.clone();
                            s.show_toast_with_action(
                                format!("已隐藏 {}", m.label),
                                crate::state::ToastTone::Info,
                                "撤销",
                                move || {
                                    let k = undo_key.clone();
                                    s.update_models(|p| {
                                        p.asr_visibility.insert(k, true);
                                        p.sync_provider_services();
                                    });
                                },
                            );
                        }
                    }
                },
            )
            .disabled(disabled),
        )
}

#[derive(Clone)]
struct LlmEntry {
    id: String,
    label: String,
    shown_by_default: bool,
    user_added: bool,
    acp_options: Vec<cloud::wire::AcpModelOption>,
    acp_default_reasoning: String,
}

fn provider_llm_entries(
    p: &application::Preferences,
    provider_id: &str,
    adapter: &str,
    is_acp: bool,
) -> Vec<LlmEntry> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if is_acp {
        if let Some(cp) = p.custom_providers.iter().find(|c| c.id == provider_id)
            && let Some(snap) = &cp.acp
        {
            for m in &snap.models {
                if seen.insert(m.id.clone()) {
                    out.push(LlmEntry {
                        id: m.id.clone(),
                        label: if m.label.trim().is_empty() {
                            m.id.clone()
                        } else {
                            m.label.clone()
                        },
                        shown_by_default: true,
                        user_added: false,
                        acp_options: m.reasoning_options.clone(),
                        acp_default_reasoning: m.default_reasoning.clone(),
                    });
                }
            }
        }
    } else {
        for rec in recommended_llm_models(adapter) {
            if !services::is_hidden_llm_model(adapter, &rec.id) && seen.insert(rec.id.clone()) {
                out.push(LlmEntry {
                    id: rec.id.clone(),
                    label: rec.label.clone(),
                    shown_by_default: rec.shown_by_default.unwrap_or(true),
                    user_added: false,
                    acp_options: Vec::new(),
                    acp_default_reasoning: String::new(),
                });
            }
        }
    }
    if let Some(remote) = p.remote_llm_models.get(provider_id) {
        for raw in remote {
            let id = raw.trim();
            if !id.is_empty()
                && !services::is_hidden_llm_model(adapter, id)
                && seen.insert(id.to_owned())
            {
                out.push(LlmEntry {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    shown_by_default: false,
                    user_added: false,
                    acp_options: Vec::new(),
                    acp_default_reasoning: String::new(),
                });
            }
        }
    }
    if let Some(missing) = p.remote_missing_models.get(provider_id) {
        for raw in missing {
            let id = raw.trim();
            if !id.is_empty()
                && !services::is_hidden_llm_model(adapter, id)
                && seen.insert(id.to_owned())
            {
                out.push(LlmEntry {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    shown_by_default: true,
                    user_added: false,
                    acp_options: Vec::new(),
                    acp_default_reasoning: String::new(),
                });
            }
        }
    }
    if let Some(manual) = p.provider_models.get(provider_id) {
        for raw in manual {
            let id = raw.trim();
            if !id.is_empty()
                && !services::is_hidden_llm_model(adapter, id)
                && seen.insert(id.to_owned())
            {
                out.push(LlmEntry {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    shown_by_default: true,
                    user_added: true,
                    acp_options: Vec::new(),
                    acp_default_reasoning: String::new(),
                });
            }
        }
    }
    out
}

fn is_llm_shown(p: &application::Preferences, provider_id: &str, entry: &LlmEntry) -> bool {
    let key = application::Preferences::llm_visibility_key(provider_id, &entry.id);
    p.asr_visibility
        .get(&key)
        .copied()
        .unwrap_or(entry.shown_by_default)
}

fn thinking_label(code: &str) -> &'static str {
    match code.trim().to_ascii_lowercase().as_str() {
        "" | "zero" | "none" | "off" | "disabled" => "不思考",
        "minimal" => "思考：极低",
        "low" => "思考：低",
        "medium" | "med" => "思考：中",
        "high" => "思考：高",
        "xhigh" | "extra" | "extra_high" => "思考：超高",
        "max" => "思考：最高",
        _ => "不思考",
    }
}

pub(crate) fn thinking_picker(
    s: Studio,
    provider_id: String,
    model_id: String,
    options: Vec<(String, String)>,
    default_value: String,
    disabled: impl Fn() -> bool + Copy + 'static,
) -> View {
    let t = theme();
    let open = signal(false);
    let place_up = signal(false);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let vis_key = stored(application::Preferences::llm_visibility_key(
        &provider_id,
        &model_id,
    ));
    let opts = stored(options);
    let def = stored(default_value);
    let current = move || {
        let saved = s
            .prefs
            .with(|p| p.llm_thinking.get(&vis_key.get()).cloned())
            .unwrap_or_default();
        let list = opts.get();
        if let Some((_, lbl)) = list
            .iter()
            .find(|(v, _)| v.eq_ignore_ascii_case(saved.trim()))
        {
            return lbl.clone();
        }
        let d = def.get();
        if let Some((_, lbl)) = list.iter().find(|(v, _)| v.eq_ignore_ascii_case(d.trim())) {
            return lbl.clone();
        }
        list.first()
            .map(|(_, lbl)| lbl.clone())
            .unwrap_or_else(|| "不思考".into())
    };
    let close = move || {
        open.set(false);
        cursor.set(None);
    };
    let toggle = move || {
        if untracked(disabled) {
            return;
        }
        if open.get_untracked() {
            close();
            return;
        }
        let saved = s
            .prefs
            .with_untracked(|p| p.llm_thinking.get(&vis_key.get()).cloned())
            .unwrap_or_else(|| def.get());
        let list = opts.get();
        cursor.set(
            list.iter()
                .position(|(v, _)| v.eq_ignore_ascii_case(&saved) || (saved.is_empty() && *v == def.get())),
        );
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
        .child(
            action("思考程度", toggle)
                .element_ref(&anchor)
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    disabled: disabled(),
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..Default::default()
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp") && !open.get_untracked() {
                        toggle();
                    }
                })
                .disabled(disabled)
                .h(px(26.))
                .min_w(px(88.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.surface_bg())
                .shadow(control_shadow())
                .justify_between()
                .gap(px(4.))
                .child(
                    text(move || crate::i18n::t(&current()).into_owned())
                        .font_family(FONT)
                        .text_size(px(12.))
                        .text_color(rgb(t.fg)),
                )
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                        .child(glyph("M6 9l6 6 6-6", t.muted, 12.)),
                ),
        )
        .child(dynamic(move || {
            if !open.get() || outgoing() {
                return view().into_element();
            }
            let saved = s
                .prefs
                .with(|p| p.llm_thinking.get(&vis_key.get()).cloned())
                .unwrap_or_else(|| def.get());
            let list = opts.get();
            let count = list.len();
            let vals_enter: Vec<String> = list.iter().map(|(v, _)| v.clone()).collect();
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
                        && let Some(next_val) = vals_enter.get(i)
                    {
                        let chosen = next_val.clone();
                        s.update_models(|p| {
                            p.llm_thinking.insert(vis_key.get(), chosen);
                            p.sync_provider_services();
                        });
                        close();
                        anchor.focus();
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
                    close();
                    anchor.focus();
                })
                .on_press_outside(move |_: &Point<Points>| close())
                .child(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .label(crate::i18n::t("思考程度").into_owned())
                        .min_w(px(112.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .shadow(menu_shadow())
                        .p(px(4.))
                        .children(list.into_iter().enumerate().map(move |(idx, (val, lbl))| {
                            let active = saved.eq_ignore_ascii_case(&val)
                                || (saved.is_empty() && val == def.get());
                            let next_val = val.clone();
                            action(&lbl, move || {
                                s.update_models(|p| {
                                    p.llm_thinking.insert(vis_key.get(), next_val.clone());
                                    p.sync_provider_services();
                                });
                                close();
                                anchor.focus();
                            })
                            .role(AccessibilityRole::Option)
                            .accessibility_state(AccessibilityState {
                                selected: active,
                                ..Default::default()
                            })
                            .h(px(28.))
                            .w_full()
                            .px(px(8.))
                            .rounded(px(4.))
                            .justify_start()
                            .bg(move || -> AdaptiveColor {
                                if active {
                                    rgb(t.soft).into()
                                } else if cursor.get() == Some(idx) {
                                    t.hover_bg().into()
                                } else {
                                    rgba(0).into()
                                }
                            })
                            .hover(move |v| v.bg(t.hover_bg()))
                            .child(line(lbl, 12., if active { t.accent } else { t.fg }))
                        })),
                )
                .into_element()
        }))
}

/// 对齐主分支 `merge_remote_models`：仅对曾拉取且被启用/自定义/选中的下线远端模型保留条目并标「远端已移除」，
/// 手动添加与未拉取的内置推荐模型不会被误标。
fn merge_remote_models_in_prefs(
    p: &mut application::Preferences,
    provider_id: &str,
    fetched: Vec<String>,
) {
    let mut normalized: Vec<String> = fetched
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    normalized.sort_by_key(|s| s.to_lowercase());
    normalized.dedup();

    let mut prev_candidates = p
        .remote_llm_models
        .get(provider_id)
        .cloned()
        .unwrap_or_default();
    if let Some(old_missing) = p.remote_missing_models.get(provider_id) {
        prev_candidates.extend(old_missing.iter().cloned());
    }
    let manual = p
        .provider_models
        .get(provider_id)
        .cloned()
        .unwrap_or_default();
    let mut missing = Vec::new();
    for old_id in prev_candidates {
        if normalized.iter().any(|cur| cur == &old_id)
            || manual.iter().any(|m| m == &old_id)
            || missing.iter().any(|m| m == &old_id)
        {
            continue;
        }
        let vis_key = application::Preferences::llm_visibility_key(provider_id, &old_id);
        let svc_id = format!("provider:{provider_id}:{old_id}");
        let kept = p.asr_visibility.get(&vis_key).copied() == Some(true)
            || p.llm_thinking.contains_key(&vis_key)
            || p.selection.routes.values().any(|r| r == &svc_id);
        if kept {
            missing.push(old_id);
        }
    }
    missing.sort_by_key(|s| s.to_lowercase());
    p.remote_llm_models
        .insert(provider_id.to_owned(), normalized);
    if missing.is_empty() {
        p.remote_missing_models.remove(provider_id);
    } else {
        p.remote_missing_models
            .insert(provider_id.to_owned(), missing);
    }
    p.models_fetched_at
        .insert(provider_id.to_owned(), chrono::Utc::now().timestamp());
}

fn format_synced_at(ts: i64) -> String {
    let secs = if ts > 10_000_000_000 { ts / 1000 } else { ts };
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn llm_group(
    s: Studio,
    provider_id: String,
    adapter: String,
    is_acp: bool,
    query: Signal<String>,
) -> View {
    let t = theme();
    let pid = stored(provider_id);
    let adp = stored(adapter);
    let ready = move || s.prefs.with(|p| p.provider_llm_ready(&pid.get()));
    let hidden_count = move || {
        s.prefs.with(|p| {
            let id = pid.get();
            provider_llm_entries(p, &id, &adp.get(), is_acp)
                .into_iter()
                .filter(|e| !is_llm_shown(p, &id, e))
                .count()
        })
    };
    let can_config_cloud_thinking = !is_acp && adp.get() != "ppio";
    let refreshing_remote = signal(false);
    let auto_fetched = stored(false);
    let trigger_remote_fetch = move |silent: bool| {
        if s.preview || refreshing_remote.get_untracked() || !untracked(ready) {
            return;
        }
        let id_now = pid.get();
        let adapter_now = adp.get();
        let conn_snapshot = |p: &application::Preferences, id: &str, adp: &str| {
            let cp = p.custom_providers.iter().find(|c| c.id == id);
            let ep = cp
                .map(|c| {
                    if !c.endpoint.trim().is_empty() {
                        c.endpoint.clone()
                    } else {
                        services::official_llm_endpoint(c.adapter())
                            .unwrap_or_default()
                            .to_owned()
                    }
                })
                .or_else(|| services::official_llm_endpoint(adp).map(str::to_owned))
                .unwrap_or_default();
            let acc = if let Some(c) = cp {
                services::custom_provider_account(c)
            } else if id == "volcengine" {
                cloud::account_field("volcengine", "arkApiKey")
            } else {
                cloud::account(id)
            };
            let ws = if adp == "bailian" {
                p.bailian_workspace_id_for(id).map(str::to_owned)
            } else {
                None
            };
            let is_builtin = cloud::PROVIDERS.iter().any(|(pid, _)| *pid == id);
            let exists = cp.is_some()
                || (is_builtin
                    && !p.hidden_builtin_providers.iter().any(|h| h == id)
                    && (services::official_llm_endpoint(adp).is_some()
                        || matches!(id, "bailian" | "volcengine" | "siliconflow")));
            (exists, ep, acc, ws)
        };
        let (exists, ep, acc, ws) =
            s.prefs.with_untracked(|p| conn_snapshot(p, &id_now, &adapter_now));
        if !exists || ep.is_empty() {
            if !silent {
                s.message
                    .set("当前供应商暂不支持自动刷新远端模型列表".into());
            }
            return;
        }
        // 请求前先记录尝试时间，避免鉴权失败或不支持模型列表的供应商在每次访问时重复自动拉取。
        let attempted_at = chrono::Utc::now().timestamp();
        s.prefs.update(|p| {
            p.models_attempted_at.insert(id_now.clone(), attempted_at);
        });
        refreshing_remote.set(true);
        let dir = services::directory();
        let dir_after = dir.clone();
        let ep_check = ep.clone();
        let acc_check = acc.clone();
        let ws_check = ws.clone();
        let adapter_check = adapter_now.clone();
        s.spawn_app(async move {
            let res = nsh_core::element::blocking(move || {
                let fp_before = services::credential_fingerprint(dir.clone(), &acc)?;
                let fetched = crate::engine::local_runtime()?.block_on(
                    services::fetch_remote_llm_models(
                        &ep,
                        dir,
                        &acc,
                        &adapter_now,
                        ws.as_deref(),
                    ),
                )?;
                Ok::<_, String>((fetched, fp_before))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            refreshing_remote.try_set(false);
            match res {
                Ok((models, fp_before)) => {
                    if models.iter().all(|m| m.trim().is_empty()) {
                        if !silent {
                            s.message
                                .try_set("供应商没有返回可用模型，已保留原模型列表".into());
                        }
                        return;
                    }
                    let (still_exists, cur_ep, cur_acc, cur_ws) = s
                        .prefs
                        .with_untracked(|p| conn_snapshot(p, &id_now, &adapter_check));
                    let cur_acc_bg = cur_acc.clone();
                    let fp_after = nsh_core::element::blocking(move || {
                        services::credential_fingerprint(dir_after, &cur_acc_bg)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten();
                    if !still_exists
                        || cur_ep != ep_check
                        || cur_acc != acc_check
                        || cur_ws != ws_check
                        || fp_after != fp_before
                    {
                        if !silent {
                            s.message
                                .try_set("供应商配置在获取模型期间发生变化，请重新刷新".into());
                        }
                        return;
                    }
                    let count = models.len();
                    s.update_models(|p| {
                        merge_remote_models_in_prefs(p, &id_now, models);
                        p.sync_provider_services();
                    });
                    if !silent {
                        s.message.try_set(format!("已同步 {count} 个远端模型"));
                    }
                }
                Err(e) => {
                    if !silent {
                        s.message.try_set(e);
                    }
                }
            }
        });
    };
    if !is_acp && !s.preview {
        effect(move || {
            let is_ready = ready();
            let never_tried = s.prefs.with(|p| {
                let id = pid.get();
                !p.models_fetched_at.contains_key(&id) && !p.models_attempted_at.contains_key(&id)
            });
            if is_ready && never_tried && !auto_fetched.get() {
                auto_fetched.replace(true);
                trigger_remote_fetch(true);
            }
        });
    }

    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .pt(px(28.))
                .pb(px(4.))
                .gap(px(8.))
                .child(group("大模型").pt(px(0.)).pb(px(0.)))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.))
                        .when(!is_acp, |v| {
                            v.child(line("每百万 token 输入 / 输出", 11.5, t.subtle))
                        })
                        .child(dynamic(move || {
                            let id_now = pid.get();
                            let fetched = s.prefs.with(|p| {
                                if is_acp {
                                    p.custom_providers
                                        .iter()
                                        .find(|c| c.id == id_now)
                                        .and_then(|c| c.acp.as_ref())
                                        .and_then(|a| a.fetched_at)
                                        .map(|v| v as i64)
                                } else {
                                    p.models_fetched_at.get(&id_now).copied()
                                }
                            });
                            let label = match fetched.map(format_synced_at) {
                                Some(ts) if !ts.is_empty() => format!("上次同步 {ts}"),
                                _ => "尚未拉取".into(),
                            };
                            view().child(line(label, 11.5, t.faint))
                        }))
                        .child(
                            action("刷新模型", move || {
                                if is_acp {
                                    let id_now = pid.get();
                                    if s.prefs.with_untracked(|p| {
                                        p.custom_providers.iter().any(|c| c.id == id_now)
                                    }) {
                                        start_probe_acp(s, id_now);
                                    }
                                } else {
                                    trigger_remote_fetch(false);
                                }
                            })
                            .disabled(move || {
                                let busy = if is_acp {
                                    s.acp_probing.with(|set| set.contains(&pid.get()))
                                } else {
                                    !ready() || refreshing_remote.get()
                                };
                                busy || s.mode_locked()
                            })
                            .opacity(move || if is_acp || ready() { 1.0_f32 } else { 0.45 })
                            .child(
                                text(move || {
                                    let busy = if is_acp {
                                        s.acp_probing.with(|set| set.contains(&pid.get()))
                                    } else {
                                        refreshing_remote.get()
                                    };
                                    crate::i18n::t(if busy {
                                        "刷新中…"
                                    } else {
                                        "刷新模型"
                                    })
                                    .into_owned()
                                })
                                .font_family(FONT)
                                .text_color(rgb(t.muted))
                                .text_size(px(12.)),
                            ),
                        )
                        .child(
                            action("添加大模型", move || {
                                if untracked(ready) {
                                    s.llm_picker_provider.set(Some(pid.get()));
                                    s.modal.set(Some(LLM_PICKER_DIALOG));
                                }
                            })
                            .disabled(move || !ready() || s.mode_locked())
                            .opacity(move || if ready() { 1.0_f32 } else { 0.45 })
                            .child(
                                text(move || {
                                    let n = hidden_count();
                                    let raw = if n == 0 {
                                        "＋ 添加模型".into()
                                    } else {
                                        format!("＋ 添加模型 · {n}")
                                    };
                                    crate::i18n::t(&raw).into_owned()
                                })
                                .font_family(FONT)
                                .text_color(rgb(t.muted))
                                .text_size(px(12.)),
                            ),
                        ),
                ),
        )
        .child(dynamic(move || {
            let q = query.get();
            let searching = !q.trim().is_empty();
            let id = pid.get();
            let adapter_str = adp.get();
            let is_ready = ready();
            let all_entries = s
                .prefs
                .with(|p| provider_llm_entries(p, &id, &adapter_str, is_acp));
            let rows: Vec<(LlmEntry, bool)> = all_entries
                .iter()
                .filter_map(|e| {
                    let shown = s.prefs.with(|p| is_llm_shown(p, &id, e));
                    if searching {
                        matches_query(&q, &e.label, &e.id).then(|| (e.clone(), shown))
                    } else if shown {
                        Some((e.clone(), true))
                    } else {
                        None
                    }
                })
                .collect();

            if all_entries.is_empty() {
                let msg = if is_ready {
                    "还没有模型，点右上「添加模型」手动添加"
                } else if is_acp {
                    "连接并登录 Agent 后将自动列出可用模型"
                } else {
                    "填写密钥后可启用大模型"
                };
                return view()
                    .min_h(px(40.))
                    .justify_center()
                    .child(line(msg, 13., t.subtle));
            }
            if rows.is_empty() {
                let msg = if searching {
                    "没有匹配的模型"
                } else {
                    "暂未启用大模型，点右上「添加模型」开启"
                };
                return view()
                    .min_h(px(40.))
                    .justify_center()
                    .child(line(msg, 13., t.subtle));
            }

            view().children(rows.into_iter().map(move |(entry, shown)| {
                let disabled = move || s.mode_locked() || !ready();
                let price = (!is_acp)
                    .then(|| llm_price(&adp.get(), &entry.id))
                    .flatten();
                let mid_toggle = entry.id.clone();
                let mid_del = entry.id.clone();
                let mid_think = entry.id.clone();
                let label_title = entry.label.clone();
                let user_added = entry.user_added;
                let acp_opts = entry.acp_options.clone();
                let acp_def = entry.acp_default_reasoning.clone();
                view()
                    .flex_row()
                    .items_center()
                    .min_h(px(42.))
                    .gap(px(10.))
                    .mx(px(-8.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .hover(move |v| v.bg(t.hover_bg()))
                    .opacity(move || if disabled() { 0.5_f32 } else { 1. })
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .min_w(px(0.))
                            .flex_1()
                            .child(
                                line(&label_title, 13.5, t.fg)
                                    .truncate()
                                    .tooltip(tip(&entry.id)),
                            )
                            .when(user_added, |v| v.child(line("手动", 11.5, t.faint)))
                            .when(
                                !is_acp
                                    && !user_added
                                    && s.prefs.with(|p| {
                                        p.remote_missing_models.get(&id).is_some_and(|list| {
                                            list.iter().any(|r| r == &entry.id)
                                        })
                                    }),
                                |v| {
                                    v.child(
                                        view()
                                            .rounded(px(4.))
                                            .bg(rgb(blend(t.bg, t.warn, 16)))
                                            .px(px(5.))
                                            .py(px(1.))
                                            .child(line("远端已移除", 11., t.warn)),
                                    )
                                },
                            )
                            .when(!shown, |v| {
                                v.child(
                                    view()
                                        .rounded(px(4.))
                                        .bg(t.hover_bg())
                                        .px(px(5.))
                                        .py(px(1.))
                                        .child(line("未显示", 11., t.subtle)),
                                )
                            }),
                    )
                    .when(price.is_some(), |v| v.child(price_badge(price)))
                    .when(shown && is_acp && !acp_opts.is_empty(), |v| {
                        let options = acp_opts
                            .iter()
                            .map(|o| {
                                let translated = thinking_label(&o.value);
                                let lbl = if o.label.trim().is_empty() || translated != "不思考" {
                                    translated.to_owned()
                                } else {
                                    o.label.clone()
                                };
                                (o.value.clone(), lbl)
                            })
                            .collect();
                        v.child(thinking_picker(
                            s,
                            pid.get(),
                            mid_think.clone(),
                            options,
                            acp_def.clone(),
                            disabled,
                        ))
                    })
                    .when(shown && can_config_cloud_thinking, |v| {
                        let options = vec![
                            ("zero".into(), "不思考".into()),
                            ("low".into(), "思考：低".into()),
                            ("high".into(), "思考：高".into()),
                        ];
                        v.child(thinking_picker(
                            s,
                            pid.get(),
                            mid_think.clone(),
                            options,
                            "zero".into(),
                            disabled,
                        ))
                    })
                    .when(user_added, |v| {
                        v.child(
                            crate::widgets::danger_icon_button(
                                "删除手动模型",
                                "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                                16.,
                                move || {
                                    let svc_id = format!("provider:{}:{}", pid.get(), mid_del);
                                    let is_default = s.prefs.with_untracked(|p| {
                                        p.default_service().is_some_and(|svc| svc.id == svc_id)
                                    });
                                    if is_default {
                                        s.message.set(
                                            "这个模型正被用作默认大模型，请先在「用途」里换掉。"
                                                .into(),
                                        );
                                        return;
                                    }
                                    s.update_models(|p| {
                                        if let Some(list) = p.provider_models.get_mut(&pid.get()) {
                                            list.retain(|item| item != &mid_del);
                                        }
                                        let key = application::Preferences::llm_visibility_key(
                                            &pid.get(),
                                            &mid_del,
                                        );
                                        p.asr_visibility.remove(&key);
                                        p.llm_thinking.remove(&key);
                                        p.sync_provider_services();
                                    });
                                },
                            )
                            .disabled(disabled),
                        )
                    })
                    .child({
                        let label_for_cb = label_title.clone();
                        switch(
                            &label_title,
                            move || shown,
                            move || {
                                if untracked(disabled) {
                                    return;
                                }
                                let is_default = shown
                                    && s.prefs.with_untracked(|p| {
                                        let svc_id =
                                            format!("provider:{}:{}", pid.get(), mid_toggle);
                                        p.default_service().is_some_and(|svc| svc.id == svc_id)
                                    });
                                let key = application::Preferences::llm_visibility_key(
                                    &pid.get(),
                                    &mid_toggle,
                                );
                                let key_undo = key.clone();
                                let label_undo = label_for_cb.clone();
                                s.update_models(|p| {
                                    p.asr_visibility.insert(key, !shown);
                                    p.sync_provider_services();
                                });
                                if shown && query.with_untracked(|v| v.trim().is_empty()) {
                                    let msg = if is_default {
                                        format!("已隐藏原默认模型 {label_undo}")
                                    } else {
                                        format!("已隐藏 {label_undo}")
                                    };
                                    s.show_toast_with_action(
                                        msg,
                                        crate::state::ToastTone::Info,
                                        "撤销",
                                        move || {
                                            let k = key_undo.clone();
                                            s.update_models(|p| {
                                                p.asr_visibility.insert(k, true);
                                                p.sync_provider_services();
                                            });
                                        },
                                    );
                                }
                            },
                        )
                        .disabled(disabled)
                    })
            }))
        }))
}

fn shared_plugin_models(
    p: &application::Preferences,
    provider_id: &str,
    match_cat: fn(&str) -> bool,
) -> Vec<(String, String, String)> {
    p.extensions
        .iter()
        .filter(|ext| ext.credential_provider.as_deref() == Some(provider_id))
        .flat_map(|ext| ext.models.iter())
        .filter(|m| match_cat(&m.category))
        .map(|m| (m.id.clone(), m.label.clone(), m.category.clone()))
        .collect()
}

fn is_asr_category(cat: &str) -> bool {
    matches!(cat, "realtime" | "file")
}

fn shared_plugin_model_row(
    s: Studio,
    provider_id: &'static str,
    mid: String,
    label: String,
    category: Option<String>,
    allow_undo: impl Fn() -> bool + Copy + 'static,
) -> View {
    let t = theme();
    let disabled = move || s.mode_locked() || !s.prefs.with(|p| p.asr_keys.contains(provider_id));
    let mid_slot = stored(mid);
    let checked = move || {
        s.prefs.with(|p| {
            p.asr_visibility
                .get(&mid_slot.get())
                .copied()
                .unwrap_or(true)
        })
    };
    let lbl_for_cb = label.clone();
    view()
        .flex_row()
        .items_center()
        .min_h(px(42.))
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(6.))
        .hover(move |v| v.bg(t.hover_bg()))
        .opacity(move || if disabled() { 0.5_f32 } else { 1. })
        .child(line(&label, 13.5, t.fg).truncate().min_w(px(0.)).flex_1())
        .when_some(category, |v, cat| v.child(mode_badge(cat == "realtime")))
        .child(
            switch(&label, checked, move || {
                let next = !untracked(checked);
                s.prefs.update(|p| {
                    p.asr_visibility.insert(mid_slot.get(), next);
                });
                if !next && allow_undo() {
                    let lbl = lbl_for_cb.clone();
                    let undo_key = mid_slot.get();
                    s.show_toast_with_action(
                        format!("已隐藏 {lbl}"),
                        crate::state::ToastTone::Info,
                        "撤销",
                        move || {
                            let k = undo_key.clone();
                            s.update_models(|p| {
                                p.asr_visibility.insert(k, true);
                                p.sync_provider_services();
                            });
                        },
                    );
                }
            })
            .disabled(disabled),
        )
}

pub fn panel(s: Studio, tab: usize, all: bool) -> View {
    let (id, _) = provider(tab).expect("供应商目录");
    let t = theme();
    let query = signal(String::new());
    let category = signal(0usize);
    let adapter = services::provider_adapter(id).unwrap_or(id);
    let has_builtin_asr = cloud::models().any(|m| m.provider_id == id);
    let has_builtin_translation = cloud::translations().any(|m| m.provider == id);
    let has_llm = services::official_llm_endpoint(adapter).is_some();
    let has_asr = computed(move || {
        has_builtin_asr
            || s.prefs
                .with(|p| !shared_plugin_models(p, id, is_asr_category).is_empty())
    });
    let has_translation = computed(move || {
        has_builtin_translation
            || s.prefs
                .with(|p| !shared_plugin_models(p, id, |c| c == "translation").is_empty())
    });
    let has_live_interpret = computed(move || {
        s.prefs
            .with(|p| !shared_plugin_models(p, id, |c| c == "liveInterpret").is_empty())
    });

    let count = move || {
        s.prefs.with(|p| {
            let builtin = cloud::models()
                .filter(|m| m.provider_id == id && !p.visible_asr(m))
                .count();
            let plugin = shared_plugin_models(p, id, is_asr_category)
                .into_iter()
                .filter(|(mid, _, _)| !p.asr_visibility.get(mid).copied().unwrap_or(true))
                .count();
            builtin + plugin
        })
    };
    let filter = signal(usize::from(all && untracked(count) == 0));
    let multiple = move || {
        s.prefs.with(|p| {
            cloud::models().filter(|m| m.provider_id == id).count()
                + shared_plugin_models(p, id, is_asr_category).len()
                > 1
        })
    };
    let both = move || {
        s.prefs.with(|p| {
            let extras = shared_plugin_models(p, id, is_asr_category);
            let has_rt = cloud::models().any(|m| m.provider_id == id && m.category == "realtime")
                || extras.iter().any(|(_, _, cat)| cat == "realtime");
            let has_file = cloud::models().any(|m| m.provider_id == id && m.category == "file")
                || extras.iter().any(|(_, _, cat)| cat == "file");
            has_rt && has_file
        })
    };

    let sections = move || {
        let q = query.get();
        let which = filter.get();
        let list = cloud::models()
            .filter(|m| {
                m.provider_id == id
                    && matches_query(&q, &m.label, &m.id)
                    && if all {
                        match which {
                            0 => !s.prefs.with(|p| p.visible_asr(m)),
                            2 => m.category == "realtime",
                            3 => m.category == "file",
                            _ => true,
                        }
                    } else {
                        !q.trim().is_empty() || s.prefs.with(|p| p.visible_asr(m))
                    }
            })
            .collect::<Vec<_>>();
        let plugin_list: Vec<(String, String, String)> = s.prefs.with(|p| {
            shared_plugin_models(p, id, is_asr_category)
                .into_iter()
                .filter(|(mid, label, cat)| {
                    let visible = p.asr_visibility.get(mid).copied().unwrap_or(true);
                    matches_query(&q, label, mid)
                        && if all {
                            match which {
                                0 => !visible,
                                2 => cat == "realtime",
                                3 => cat == "file",
                                _ => true,
                            }
                        } else {
                            !q.trim().is_empty() || visible
                        }
                })
                .collect()
        });
        if list.is_empty() && plugin_list.is_empty() {
            return view()
                .pt(px(14.))
                .child(line("没有匹配的模型", 13., t.muted));
        }
        let allow_undo = move || !all && query.with(|v| v.trim().is_empty());
        view()
            .children(list.into_iter().map(move |m| model_row(s, m, allow_undo)))
            .children(plugin_list.into_iter().map(move |(mid, label, cat)| {
                shared_plugin_model_row(s, id, mid, label, Some(cat), allow_undo)
            }))
    };

    let cat_kinds = computed(move || {
        let mut list: Vec<&'static str> = Vec::new();
        if has_asr.get() {
            list.push("asr");
        }
        if has_translation.get() {
            list.push("translation");
        }
        if has_llm {
            list.push("llm");
        }
        if has_live_interpret.get() {
            list.push("liveInterpret");
        }
        list
    });
    let show_cat_tabs = computed(move || !all && cat_kinds.with(|v| v.len() > 1));
    effect(move || {
        let len = cat_kinds.with(Vec::len);
        if category.get_untracked() > len {
            category.set(0);
        }
    });
    let show_kind = move |target: &'static str| -> bool {
        if all || !show_cat_tabs.get() {
            return true;
        }
        let idx = category.get();
        if idx == 0 {
            return true;
        }
        cat_kinds.with(|list| list.get(idx - 1).copied() == Some(target))
    };

    view()
        .when(!all, |v| {
            if id == "volcengine" {
                let speech_acc = stored(cloud::account("volcengine"));
                let ark_acc = stored(cloud::account_field("volcengine", "arkApiKey"));
                v.child(secret_field(
                    s,
                    "语音 API Key",
                    "volcengine".into(),
                    move || speech_acc.get(),
                    key_url_for("volcengine"),
                ))
                .child(secret_field(
                    s,
                    "方舟 API Key",
                    "volcengine:arkApiKey".into(),
                    move || ark_acc.get(),
                    key_url_for("volcengine:arkApiKey"),
                ))
            } else if id == "bailian" {
                v.child(api_key(s, id.into(), cloud::account(id), Some(id)))
                    .child(config_field(
                        s,
                        "bailian".into(),
                        "workspaceId".into(),
                        "业务空间 ID（可选）".into(),
                        "text".into(),
                        "留空使用默认业务空间".into(),
                    ))
            } else {
                v.child(api_key(s, id.into(), cloud::account(id), Some(id)))
            }
        })
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(10.))
                .items_center()
                .mt(px(if all { 0. } else { 24. }))
                .when(!all, |v| {
                    v.child(when(
                        move || show_cat_tabs.get(),
                        move || {
                            dynamic(move || {
                                let asr_n = s.prefs.with(|p| {
                                    cloud::models()
                                        .filter(|m| m.provider_id == id && p.visible_asr(m))
                                        .count()
                                        + shared_plugin_models(p, id, is_asr_category)
                                            .into_iter()
                                            .filter(|(mid, _, _)| {
                                                p.asr_visibility.get(mid).copied().unwrap_or(true)
                                            })
                                            .count()
                                });
                                let mt_n = s.prefs.with(|p| {
                                    cloud::translations()
                                        .filter(|m| {
                                            m.provider == id
                                                && p.asr_visibility
                                                    .get(m.id)
                                                    .copied()
                                                    .unwrap_or(true)
                                        })
                                        .count()
                                        + shared_plugin_models(p, id, |c| c == "translation")
                                            .into_iter()
                                            .filter(|(mid, _, _)| {
                                                p.asr_visibility.get(mid).copied().unwrap_or(true)
                                            })
                                            .count()
                                });
                                let llm_n = s.prefs.with(|p| {
                                    provider_llm_entries(p, id, adapter, false)
                                        .iter()
                                        .filter(|e| is_llm_shown(p, id, e))
                                        .count()
                                });
                                let mut labels = vec!["全部".to_owned()];
                                if has_asr.get() {
                                    labels.push(format!("识别 {asr_n}"));
                                }
                                if has_translation.get() {
                                    labels.push(format!("翻译 {mt_n}"));
                                }
                                if has_llm {
                                    labels.push(format!("大模型 {llm_n}"));
                                }
                                if has_live_interpret.get() {
                                    let li_n = s.prefs.with(|p| {
                                        p.extensions
                                            .iter()
                                            .filter(|ext| {
                                                ext.credential_provider.as_deref() == Some(id)
                                            })
                                            .flat_map(|ext| ext.models.iter())
                                            .filter(|m| {
                                                m.category == "liveInterpret"
                                                    && p.asr_visibility
                                                        .get(&m.id)
                                                        .copied()
                                                        .unwrap_or(true)
                                            })
                                            .count()
                                    });
                                    labels.push(format!("同声传译 {li_n}"));
                                }
                                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                                fitted_segments(
                                    &refs,
                                    move || category.get(),
                                    move |i| category.set(i),
                                )
                            })
                        },
                    ))
                })
                .when(all, |v| {
                    v.child(dynamic(move || {
                        let (hidden_n, all_n) = s.prefs.with(|p| {
                            let extras = shared_plugin_models(p, id, is_asr_category);
                            let all_n = cloud::models().filter(|m| m.provider_id == id).count()
                                + extras.len();
                            let hidden_n = cloud::models()
                                .filter(|m| m.provider_id == id && !p.visible_asr(m))
                                .count()
                                + extras
                                    .into_iter()
                                    .filter(|(mid, _, _)| {
                                        !p.asr_visibility.get(mid).copied().unwrap_or(true)
                                    })
                                    .count();
                            (hidden_n, all_n)
                        });
                        let labels: Vec<String> = if both() {
                            vec![
                                format!("未显示 {hidden_n}"),
                                format!("全部 {all_n}"),
                                "实时".into(),
                                "非实时".into(),
                            ]
                        } else {
                            vec![format!("未显示 {hidden_n}"), format!("全部 {all_n}")]
                        };
                        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                        fitted_segments(&refs, move || filter.get(), move |i| filter.set(i))
                    }))
                })
                .child(
                    view()
                        .relative()
                        .justify_center()
                        .min_w(px(122.))
                        .flex_1()
                        .child(
                            editor(
                                "搜索模型",
                                "搜索模型",
                                32.,
                                move || query.get(),
                                move |v| query.set(v.into()),
                            )
                            .text_size(px(13.))
                            .pl(px(36.))
                            .w_full(),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(12.))
                                .pointer_events(PointerEvents::None)
                                .child(glyph(
                                    "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                                    t.faint,
                                    16.,
                                )),
                        ),
                ),
        )
        .child(when(
            move || {
                has_asr.get()
                    && show_kind("asr")
                    && (query.with(|v| v.trim().is_empty())
                        || cloud::models().any(|m| {
                            m.provider_id == id && matches_query(&query.get(), &m.label, &m.id)
                        })
                        || s.prefs.with(|p| {
                            shared_plugin_models(p, id, is_asr_category)
                                .iter()
                                .any(|(mid, label, _)| matches_query(&query.get(), label, mid))
                        }))
            },
            move || {
                view()
                    .when(!all, |v| {
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pt(px(24.))
                                .pb(px(4.))
                                .child(group("识别模型").pt(px(0.)).pb(px(0.)))
                                .child(when(
                                    move || multiple() || count() > 0,
                                    move || {
                                        action("添加模型", move || {
                                            s.modal.set(Some((
                                                Page::Models,
                                                tab + PROVIDERS.len(),
                                            )))
                                        })
                                        .disabled(move || {
                                            !s.prefs.with(|p| p.asr_keys.contains(id))
                                        })
                                        .child(
                                            text(move || {
                                                let raw = if count() == 0 {
                                                    "＋ 添加模型".into()
                                                } else {
                                                    format!("＋ 添加模型 · {}", count())
                                                };
                                                crate::i18n::t(&raw).into_owned()
                                            })
                                            .font_family(FONT)
                                            .text_color(rgb(t.muted))
                                            .text_size(px(12.)),
                                        )
                                    },
                                )),
                        )
                    })
                    .child(dynamic(sections))
            },
        ))
        .when(!all, |v| {
            v.child(when(
                move || {
                    has_translation.get()
                        && show_kind("translation")
                        && (cloud::translations().any(|m| {
                            m.provider == id && matches_query(&query.get(), m.label, m.id)
                        }) || s.prefs.with(|p| {
                            shared_plugin_models(p, id, |c| c == "translation")
                                .iter()
                                .any(|(mid, label, _)| matches_query(&query.get(), label, mid))
                        }))
                },
                move || {
                    view()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pt(px(28.))
                                .pb(px(4.))
                                .child(group("翻译模型").pt(px(0.)).pb(px(0.)))
                                .when(has_builtin_translation, |v| {
                                    v.child(line("每百万 token 输入 / 输出", 11.5, t.subtle))
                                }),
                        )
                        .child(dynamic(move || {
                            let q = query.get();
                            let plugin_mt: Vec<(String, String)> = s.prefs.with(|p| {
                                shared_plugin_models(p, id, |c| c == "translation")
                                    .into_iter()
                                    .filter(|(mid, label, _)| matches_query(&q, label, mid))
                                    .map(|(mid, label, _)| (mid, label))
                                    .collect()
                            });
                            let allow_undo = move || query.with(|v| v.trim().is_empty());
                            view()
                                .children(
                                    cloud::translations()
                                        .filter(|m| m.provider == id && matches_query(&q, m.label, m.id))
                                        .map(|m| {
                                            let disabled = move || {
                                                s.mode_locked()
                                                    || !s.prefs.with(|p| p.asr_keys.contains(id))
                                            };
                                            let checked = move || {
                                                s.prefs.with(|p| {
                                                    p.asr_visibility.get(m.id).copied().unwrap_or(true)
                                                })
                                            };
                                            let price = translation_price(m.id);
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .min_h(px(42.))
                                                .gap(px(10.))
                                                .mx(px(-8.))
                                                .px(px(8.))
                                                .rounded(px(6.))
                                                .hover(move |v| v.bg(t.hover_bg()))
                                                .opacity(move || if disabled() { 0.5_f32 } else { 1. })
                                                .child(
                                                    line(m.label, 13.5, t.fg)
                                                        .truncate()
                                                        .min_w(px(0.))
                                                        .flex_1(),
                                                )
                                                .when(price.is_some(), |v| v.child(price_badge(price)))
                                                .child(
                                                    switch(m.label, checked, move || {
                                                        let value = !untracked(checked);
                                                        s.prefs.update(|p| {
                                                            p.asr_visibility
                                                                .insert(m.id.into(), value);
                                                        });
                                                        if !value && query.with_untracked(|v| v.trim().is_empty()) {
                                                            let undo_key = m.id.to_owned();
                                                            s.show_toast_with_action(
                                                                format!("已隐藏 {}", m.label),
                                                                crate::state::ToastTone::Info,
                                                                "撤销",
                                                                move || {
                                                                    let k = undo_key.clone();
                                                                    s.update_models(|p| {
                                                                        p.asr_visibility.insert(k, true);
                                                                        p.sync_provider_services();
                                                                    });
                                                                },
                                                            );
                                                        }
                                                    })
                                                    .disabled(disabled),
                                                )
                                        }),
                                )
                                .children(plugin_mt.into_iter().map(move |(mid, label)| {
                                    shared_plugin_model_row(s, id, mid, label, None, allow_undo)
                                }))
                        }))
                },
            ))
        })
        .when(!all && has_llm, |v| {
            v.child(when(
                move || show_kind("llm"),
                move || llm_group(s, id.to_owned(), adapter.to_owned(), false, query),
            ))
        })
        .when(!all, |v| {
            v.child(when(
                move || has_live_interpret.get() && show_kind("liveInterpret"),
                move || {
                    view()
                        .child(group("同声传译模型").pt(px(28.)).pb(px(4.)))
                        .child(dynamic(move || {
                            let q = query.get();
                            let items: Vec<(String, String)> = s.prefs.with(|p| {
                                p.extensions
                                    .iter()
                                    .filter(|ext| ext.credential_provider.as_deref() == Some(id))
                                    .flat_map(|ext| ext.models.iter())
                                    .filter(|m| {
                                        m.category == "liveInterpret"
                                            && matches_query(&q, &m.label, &m.id)
                                    })
                                    .map(|m| (m.id.clone(), m.label.clone()))
                                    .collect()
                            });
                            view().children(items.into_iter().map(|(mid, label)| {
                                let disabled = move || {
                                    s.mode_locked() || !s.prefs.with(|p| p.asr_keys.contains(id))
                                };
                                let mid_slot = stored(mid);
                                let checked = move || {
                                    s.prefs.with(|p| {
                                        p.asr_visibility.get(&mid_slot.get()).copied().unwrap_or(true)
                                    })
                                };
                                view()
                                    .flex_row()
                                    .items_center()
                                    .min_h(px(42.))
                                    .gap(px(10.))
                                    .mx(px(-8.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .hover(move |v| v.bg(t.hover_bg()))
                                    .opacity(move || if disabled() { 0.5_f32 } else { 1. })
                                    .child(line(&label, 13.5, t.fg).truncate().min_w(px(0.)).flex_1())
                                    .child({
                                        let lbl_for_cb = label.clone();
                                        switch(&label, checked, move || {
                                            let next = !untracked(checked);
                                            s.prefs.update(|p| {
                                                p.asr_visibility.insert(mid_slot.get(), next);
                                            });
                                            if !next && query.with_untracked(|v| v.trim().is_empty()) {
                                                let lbl = lbl_for_cb.clone();
                                                let undo_key = mid_slot.get();
                                                s.show_toast_with_action(
                                                    format!("已隐藏 {lbl}"),
                                                    crate::state::ToastTone::Info,
                                                    "撤销",
                                                    move || {
                                                        let k = undo_key.clone();
                                                        s.update_models(|p| {
                                                            p.asr_visibility.insert(k, true);
                                                            p.sync_provider_services();
                                                        });
                                                    },
                                                );
                                            }
                                        })
                                        .disabled(disabled)
                                    })
                            }))
                        }))
                },
            ))
        })
        .when(!all && id == "bailian", |v| v.child(advanced(s)))
}

fn apply_acp_probe_reply(
    p: &mut application::Preferences,
    provider_id: &str,
    info: cloud::wire::AcpProbeInfo,
    now_ms: u64,
) -> bool {
    let mut should_sync = false;
    if let Some(target) = p.custom_providers.iter_mut().find(|c| c.id == provider_id) {
        let preserve_bound = !info.ready
            && info.models.is_empty()
            && target
                .acp
                .as_ref()
                .is_some_and(|prev| prev.ready && !prev.models.is_empty());
        if preserve_bound {
            if let Some(snap) = target.acp.as_mut() {
                snap.auth_required = info.auth_required;
                if !info.auth_hint.is_empty() {
                    snap.auth_hint = info.auth_hint;
                }
                if !info.last_error.is_empty() {
                    snap.last_error = info.last_error;
                }
                if !info.detected_runtime.is_empty() {
                    snap.detected_runtime = info.detected_runtime;
                }
                snap.fetched_at = Some(now_ms);
            }
        } else {
            target.acp = Some(application::AcpSnapshot {
                ready: info.ready,
                auth_required: info.auth_required,
                agent_name: info.agent_name,
                agent_title: info.agent_title,
                agent_version: info.agent_version,
                detected_runtime: info.detected_runtime,
                supports_image: info.supports_image,
                auth_hint: info.auth_hint,
                last_error: info.last_error,
                models: info.models,
                fetched_at: Some(now_ms),
            });
            should_sync = true;
        }
    }
    if should_sync {
        p.sync_provider_services();
    }
    should_sync
}

fn apply_acp_probe_error(
    p: &mut application::Preferences,
    provider_id: &str,
    err: &str,
) {
    if let Some(target) = p.custom_providers.iter_mut().find(|c| c.id == provider_id) {
        let snap = target.acp.get_or_insert_with(Default::default);
        snap.last_error = err.to_owned();
    }
}

/// 异步探测 ACP 本地 Agent 连通性与可用模型（单次短命进程，结果回写至 `custom_providers`）。
pub(crate) fn start_probe_acp(s: Studio, provider_id: String) {
    if s.acp_probing
        .with_untracked(|set| set.contains(&provider_id))
    {
        return;
    }
    let Some(cp) = s
        .prefs
        .with_untracked(|p| p.custom_providers.iter().find(|c| c.id == provider_id).cloned())
    else {
        return;
    };
    s.acp_probing.update(|set| {
        set.insert(provider_id.clone());
    });
    let wire = cloud::wire::AcpWireProfile {
        id: cp.id.clone(),
        kind: cp.kind.clone(),
        display_name: cp.display_name.clone(),
        keep_loaded: cp.keep_loaded,
        command: cp.command.clone(),
        args: cp.args.clone(),
        acp_snapshot: None,
    };
    s.spawn_app(async move {
        let res = nsh_core::element::blocking(move || {
            cloud::acp_request(cloud::wire::AcpRequest::Probe(wire))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        match res {
            Ok(cloud::wire::AcpReply::Probe(info)) => {
                let ready = info.ready;
                let auth_required = info.auth_required;
                let last_error = info.last_error.clone();
                if ready {
                    s.update_models(|p| {
                        apply_acp_probe_reply(p, &provider_id, info, now_ms);
                    });
                    cloud::acp_invalidate_provider(&provider_id);
                    s.message.set("Agent 连接正常，模型列表已更新".into());
                } else {
                    s.prefs.update(|p| {
                        apply_acp_probe_reply(p, &provider_id, info, now_ms);
                    });
                    if auth_required {
                        s.message.set("请先在终端完成登录后再重新检测".into());
                    } else if !last_error.is_empty() {
                        s.message.set(last_error);
                    }
                }
            }
            Ok(_) => s.message.set("检测连接失败：响应格式不正确".into()),
            Err(err) => {
                // 探测超时或瞬时失败仅更新错误提示，不清空已绑定的模型列表与路由。
                s.prefs.update(|p| {
                    apply_acp_probe_error(p, &provider_id, &err);
                });
                s.message.set(format!("检测连接失败：{err}"));
            }
        }
        s.acp_probing.update(|set| {
            set.remove(&provider_id);
        });
    });
}

fn acp_connection_group(s: Studio, cp_id: String, simple: bool) -> View {
    let t = theme();
    let pid = stored(cp_id);
    let is_probing = move || s.acp_probing.with(|set| set.contains(&pid.get()));
    let logging_in = signal(false);
    let adv_open = signal(false);
    let error = signal(String::new());

    let saved_cmd = computed(move || {
        s.prefs.with(|p| {
            p.custom_providers
                .iter()
                .find(|c| c.id == pid.get())
                .map(|c| c.command.clone())
                .unwrap_or_default()
        })
    });
    let saved_args = computed(move || {
        s.prefs.with(|p| {
            p.custom_providers
                .iter()
                .find(|c| c.id == pid.get())
                .map(|c| application::format_cli_args(&c.args))
                .unwrap_or_default()
        })
    });
    let cmd_draft = signal(saved_cmd.get_untracked());
    let args_draft = signal(saved_args.get_untracked());
    effect(move || {
        cmd_draft.set(saved_cmd.get());
    });
    effect(move || {
        args_draft.set(saved_args.get());
    });

    let persist_advanced = move || {
        let next_cmd = cmd_draft.get_untracked().trim().to_owned();
        let next_args = application::parse_cli_args(&args_draft.get_untracked());
        let id_now = pid.get();
        let mut changed = false;
        s.prefs.update(|p| {
            if let Some(cp) = p.custom_providers.iter_mut().find(|c| c.id == id_now) {
                if cp.command != next_cmd || cp.args != next_args {
                    cp.command = next_cmd;
                    cp.args = next_args;
                    changed = true;
                }
            }
            if changed {
                p.revoke_vision_consent_for_provider(&id_now);
            }
        });
        if changed {
            cloud::acp_invalidate_provider(&id_now);
        }
    };

    view()
        .child(group("Agent 连接（ACP）").pt(px(4.)))
        .child(dynamic(move || {
            let Some(cp) = s
                .prefs
                .with(|p| p.custom_providers.iter().find(|c| c.id == pid.get()).cloned())
            else {
                return view();
            };
            let is_custom = cp.kind == "acp:custom";
            let is_claude = cp.kind == "acp:claude";
            let snap = cp.acp.clone().unwrap_or_default();
            let agent_desc = {
                let name = if !snap.agent_title.is_empty() {
                    snap.agent_title.as_str()
                } else if !snap.agent_name.is_empty() {
                    snap.agent_name.as_str()
                } else {
                    cp.display_name.as_str()
                };
                if snap.agent_version.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} {}", snap.agent_version)
                }
            };
            let (status_text, status_color) = if snap.ready {
                (format!("已就绪 · {agent_desc}"), t.success)
            } else if snap.auth_required {
                ("需先登录".to_owned(), t.warn)
            } else {
                ("尚未连接".to_owned(), t.subtle)
            };
            let status_hint = if !snap.last_error.is_empty() {
                snap.last_error.clone()
            } else if snap.ready {
                String::new()
            } else if !snap.auth_hint.is_empty() {
                snap.auth_hint.clone()
            } else {
                "点击「登录」在终端完成官方认证，再点击「检测连接」拉取可用模型。".to_owned()
            };
            let runtime_summary = if snap.detected_runtime.is_empty() {
                "自动探测".to_owned()
            } else {
                snap.detected_runtime.clone()
            };
            let keep_loaded = cp.keep_loaded;
            let cp_for_login = cp.clone();

            view()
                .child(
                    view()
                        .py(px(8.))
                        .gap(px(4.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(line("连接状态", 13.5, t.fg))
                                .child(view().flex_1())
                                .child(
                                    line(status_text, 12., status_color)
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .when(!is_custom, |v| {
                                    v.child(
                                        button(
                                            if logging_in.get() { "正在打开终端…" } else { "登录" },
                                            false,
                                            move || {
                                                if s.preview || logging_in.get_untracked() {
                                                    return;
                                                }
                                                logging_in.set(true);
                                                error.set(String::new());
                                                let wire = cloud::wire::AcpWireProfile {
                                                    id: cp_for_login.id.clone(),
                                                    kind: cp_for_login.kind.clone(),
                                                    display_name: cp_for_login.display_name.clone(),
                                                    keep_loaded: cp_for_login.keep_loaded,
                                                    command: cp_for_login.command.clone(),
                                                    args: cp_for_login.args.clone(),
                                                    acp_snapshot: None,
                                                };
                                                s.spawn_app(async move {
                                                    let res = nsh_core::element::blocking(move || {
                                                        cloud::acp_request(
                                                            cloud::wire::AcpRequest::LaunchLogin(
                                                                wire,
                                                            ),
                                                        )
                                                    })
                                                    .await
                                                    .map_err(|e| e.to_string())
                                                    .and_then(|r| r);
                                                    match res {
                                                        Ok(cloud::wire::AcpReply::Login(msg)) => {
                                                            s.message.set(if msg.is_empty() {
                                                                "已打开终端登录，请完成认证后点击「检测连接」".into()
                                                            } else {
                                                                msg
                                                            });
                                                        }
                                                        Ok(_) => {
                                                            error.try_set("启动登录终端失败".into());
                                                        }
                                                        Err(e) => {
                                                            error.try_set(format!(
                                                                "启动登录终端失败：{e}"
                                                            ));
                                                        }
                                                    }
                                                    logging_in.try_set(false);
                                                });
                                            },
                                        )
                                        .disabled(move || logging_in.get() || s.mode_locked()),
                                    )
                                })
                                .child(
                                    secondary_face(
                                        action("检测连接", move || {
                                            if s.preview || untracked(is_probing) {
                                                return;
                                            }
                                            persist_advanced();
                                            error.set(String::new());
                                            start_probe_acp(s, pid.get());
                                        })
                                        .h(px(28.))
                                        .px(px(10.))
                                        .gap(px(5.))
                                        .rounded(px(6.)),
                                    )
                                    .hover(move |v| v.bg(t.hover_bg()))
                                    .disabled(move || is_probing() || s.mode_locked())
                                    .child(glyph(
                                        "M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6",
                                        t.muted,
                                        13.,
                                    ))
                                    .child(
                                        text(move || {
                                            crate::i18n::t(if is_probing() {
                                                "正在检测…"
                                            } else {
                                                "检测连接"
                                            })
                                            .into_owned()
                                        })
                                        .font_family(FONT)
                                        .text_size(px(12.5))
                                        .text_color(rgb(t.fg)),
                                    ),
                                ),
                        )
                        .when(!status_hint.is_empty(), |v| {
                            v.child(line(status_hint, 12., t.subtle))
                        }),
                )
                .when(!simple, |v| {
                    v.child(row(
                        "运行环境与能力",
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                line(&runtime_summary, 12., t.muted)
                                    .max_w(px(240.))
                                    .truncate()
                                    .tooltip(tip(&runtime_summary)),
                            )
                            .when(snap.supports_image, |v| {
                                v.child(
                                    view()
                                        .border_1()
                                        .border_color(rgb(t.line))
                                        .rounded(px(4.))
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .child(line("支持截图", 11., t.subtle)),
                                )
                            })
                            .child(
                                view()
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .rounded(px(4.))
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .child(line("ACP v1", 11., t.subtle)),
                            ),
                    ))
                })
                .child(
                    row(
                        "后台常驻",
                        switch("后台常驻", move || keep_loaded, move || {
                            let next = !keep_loaded;
                            let id_now = pid.get();
                            s.prefs.update(|p| {
                                if let Some(target) =
                                    p.custom_providers.iter_mut().find(|c| c.id == id_now)
                                {
                                    target.keep_loaded = next;
                                }
                            });
                            cloud::acp_set_keep_loaded(&id_now, next);
                        })
                        .disabled(move || s.mode_locked()),
                    )
                    .tooltip(tip("开启后保持 Agent 进程热驻留以降低首次响应延迟；关闭则在空闲后自动退出释放内存。")),
                )
                .when(!simple, |v| {
                    v.child(
                        view()
                            .mt(px(8.))
                            .border_t_1()
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(
                                action("高级启动配置", move || adv_open.update(|v| *v = !*v))
                                    .h(px(42.))
                                    .px(px(0.))
                                    .justify_between()
                                    .child(line("高级启动配置", 13., t.fg))
                                    .child(glyph(
                                        if adv_open.get() {
                                            "M6 15l6-6 6 6"
                                        } else {
                                            "M6 9l6 6 6-6"
                                        },
                                        t.muted,
                                        14.,
                                    )),
                            )
                            .when(adv_open.get(), |v| {
                                v.child(
                                    view()
                                        .pb(px(8.))
                                        .child(
                                            row(
                                                "启动命令",
                                                editor(
                                                    "启动命令",
                                                    "自动探测默认命令",
                                                    32.,
                                                    move || cmd_draft.get(),
                                                    move |val| cmd_draft.set(val.into()),
                                                )
                                                .w(px(256.))
                                                .text_size(px(13.))
                                                .on_blur(persist_advanced)
                                                .on_submit(move |_: &str| persist_advanced()),
                                            )
                                            .tooltip(tip("留空则自动探测官方 CLI / 适配器；仅在需要指定路径时填写。")),
                                        )
                                        .child(row(
                                            "启动参数",
                                            editor(
                                                "启动参数",
                                                "留空使用默认参数（以空格分隔）",
                                                32.,
                                                move || args_draft.get(),
                                                move |val| args_draft.set(val.into()),
                                            )
                                            .w(px(256.))
                                            .text_size(px(13.))
                                            .on_blur(persist_advanced)
                                            .on_submit(move |_: &str| persist_advanced()),
                                        )),
                                )
                            }),
                    )
                })
                .when(is_claude, |v| {
                    v.child(
                        line("提示：通过 Claude Code 接入时请遵守 Anthropic 相关订阅与使用政策；「说吧！」仅调用官方未修改适配器，不存储任何账号凭据。", 12., t.warn)
                            .line_height(nsh_core::LineHeight::Multiple(1.5))
                            .pt(px(8.)),
                    )
                })
                .when(!error.with(String::is_empty), |v| {
                    v.child(line(error.get(), 12., t.err).pt(px(6.)))
                })
        }))
}

fn custom_name_row(s: Studio, id: String) -> View {
    let id = stored(id);
    let current = move || s.prefs.with_untracked(|p| provider_display_name(p, &id.get()));
    let draft = signal(current());
    let generation = signal(0u64);
    let error = signal(String::new());
    let commit = move |finish: bool| {
        generation.update(|n| *n += 1);
        let raw = draft.get_untracked();
        if raw.trim().is_empty() {
            if finish {
                draft.set(current());
            }
            error.set(String::new());
            return;
        }
        let key = id.get();
        let result = s.prefs.with_untracked(|p| services::custom_provider_name(p, &raw, Some(&key)));
        match result {
            Ok(name) => {
                error.set(String::new());
                if name != current() {
                    s.prefs.update(|p| {
                        if let Some(cp) = p.custom_providers.iter_mut().find(|cp| {
                            cp.id == key && cp.kind == "llm:custom"
                        }) {
                            cp.display_name.clone_from(&name);
                        }
                    });
                }
                if finish && name != raw {
                    draft.set(name);
                }
            }
            Err(reason) => error.set(reason),
        }
    };
    view()
        .child(row(
            "显示名称",
            editor(
                "显示名称",
                "自定义 OpenAI 兼容接口",
                32.,
                move || draft.get(),
                move |value| {
                    draft.set(value.to_owned());
                    generation.update(|n| *n += 1);
                    let token = generation.get_untracked();
                    spawn(async move {
                        timer(std::time::Duration::from_millis(500)).await;
                        if generation.try_get() == Some(token) {
                            commit(false);
                        }
                    });
                },
            )
            .w(px(256.))
            .text_size(px(13.))
            .readonly(move || s.mode_locked())
            .on_blur(move || commit(true))
            .on_submit(move |_: &str| commit(true)),
        ))
        .child(when(
            move || !error.with(String::is_empty),
            move || view().child(line(error.get(), 12., theme().err)),
        ))
}

pub fn custom_panel(s: Studio, simple: bool) -> View {
    let t = theme();
    let query = signal(String::new());
    // 仅追踪供应商身份 (id, kind)，避免修改偏好时整页重建并冲掉折叠区/输入草稿/探测状态。
    let identity = computed(move || {
        let cid = s.active_custom_provider.get()?;
        let kind = s.prefs.with(|p| {
            p.custom_providers
                .iter()
                .find(|c| c.id == cid)
                .map(|c| c.kind.clone())
        });
        Some((cid, kind))
    });
    view().child(dynamic(move || {
        let Some((cid, maybe_kind)) = identity.get() else {
            return view().child(line("请选择模型来源", 13., t.muted));
        };
        let Some(kind) = maybe_kind else {
            return view().child(line("该供应商已删除", 13., t.muted));
        };
        let is_acp = kind.starts_with("acp:");
        let is_custom_llm = kind == "llm:custom";
        let adapter = kind
            .strip_prefix("llm:")
            .or_else(|| kind.strip_prefix("acp:"))
            .unwrap_or("custom")
            .to_owned();
        let cid_ep = stored(cid.clone());
        let endpoint_saved = computed(move || {
            let target_id = cid_ep.get();
            s.prefs.with(|p| {
                p.custom_providers
                    .iter()
                    .find(|c| c.id == target_id)
                    .map(|c| c.endpoint.clone())
                    .unwrap_or_default()
            })
        });
        let ep_draft = signal(endpoint_saved.get_untracked());
        effect(move || {
            ep_draft.set(endpoint_saved.get());
        });
        let commit_endpoint = move || {
            let raw = ep_draft.get_untracked();
            let trimmed = raw.trim();
            let old_ep = endpoint_saved.get_untracked();
            if trimmed == old_ep {
                return;
            }
            let target_id = cid_ep.get();
            match services::endpoint_url(trimmed) {
                Ok(normalized) => {
                    let changed = normalized != old_ep;
                    let old_account = changed
                        .then(|| services::custom_endpoint_account(&target_id, &old_ep));
                    if let Err(e) = services::update_models_and_delete_credential(
                        s,
                        old_account.as_deref(),
                        |p| {
                            if let Some(target) =
                                p.custom_providers.iter_mut().find(|c| c.id == target_id)
                            {
                                target.endpoint = normalized.clone();
                            }
                            if changed {
                                // 更改自定义接口地址后必须清除旧密钥、旧远端模型缓存并撤销该供应商视觉授权，防止凭据或模型跨端点继承。
                                p.asr_keys.remove(&target_id);
                                p.remote_llm_models.remove(&target_id);
                                p.remote_missing_models.remove(&target_id);
                                p.models_fetched_at.remove(&target_id);
                                p.models_attempted_at.remove(&target_id);
                                p.revoke_vision_consent_for_provider(&target_id);
                            }
                            p.sync_provider_services();
                        },
                    ) {
                        s.message.set(e);
                        ep_draft.set(old_ep);
                        return;
                    }
                    if changed {
                        s.message
                            .set("接口地址已更新，请重新填写该地址对应的 API Key".into());
                    }
                }
                Err(e) => {
                    s.message.set(e);
                    ep_draft.set(old_ep);
                }
            }
        };

        let secret_account = move || {
            let id = cid_ep.get();
            s.prefs.with_untracked(|p| {
                p.custom_providers
                    .iter()
                    .find(|c| c.id == id)
                    .map(services::custom_provider_account)
                    .unwrap_or_else(|| cloud::account(&id))
            })
        };
        let key_url = key_url_for(&adapter);

        view()
            .when(is_acp, |v| {
                v.child(acp_connection_group(s, cid.clone(), simple))
            })
            .when(is_custom_llm, |v| v.child(custom_name_row(s, cid.clone())))
            .when(!is_acp, |v| {
                v.child(secret_field(
                    s,
                    "API Key",
                    cid.clone(),
                    secret_account,
                    key_url,
                ))
                .when(is_custom_llm, |v| {
                    v.child(row(
                        "接口地址",
                        editor(
                            "接口地址",
                            "https://example.com/v1/",
                            32.,
                            move || ep_draft.get(),
                            move |val| ep_draft.set(val.into()),
                        )
                        .w(px(256.))
                        .text_size(px(13.))
                        .readonly(move || s.mode_locked())
                        .on_blur(commit_endpoint)
                        .on_submit(move |_: &str| commit_endpoint()),
                    ))
                })
            })
            .child(
                view()
                    .relative()
                    .justify_center()
                    .mt(px(20.))
                    .child(
                        editor(
                            "搜索模型",
                            "搜索模型",
                            32.,
                            move || query.get(),
                            move |v| query.set(v.into()),
                        )
                        .text_size(px(13.))
                        .pl(px(36.))
                        .w_full(),
                    )
                    .child(
                        view()
                            .absolute()
                            .left(px(12.))
                            .pointer_events(PointerEvents::None)
                            .child(glyph(
                                "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                                t.faint,
                                16.,
                            )),
                    ),
            )
            .when(!is_acp && !is_custom_llm, |v| {
                let bpid = cloud::builtin_asr_provider_for_adapter(&adapter);
                let has_asr = bpid.is_some_and(|bp| cloud::models().any(|m| m.provider_id == bp));
                v.when(has_asr, |v| {
                    let bpid = bpid.unwrap();
                    let cid_asr = cid.clone();
                    v.child(group("识别模型").pt(px(24.)).pb(px(4.)))
                        .child(dynamic(move || {
                            let q = query.get();
                            let list: Vec<&'static cloud::registry::ModelInfo> = cloud::models()
                                .filter(|m| {
                                    m.provider_id == bpid && matches_query(&q, &m.label, &m.id)
                                })
                                .collect();
                            if list.is_empty() {
                                return view()
                                    .pt(px(8.))
                                    .child(line("没有匹配的模型", 13., t.muted));
                            }
                            let cid_row = cid_asr.clone();
                            view().children(list.into_iter().map(move |m| {
                                let cid_item = stored(cid_row.clone());
                                let vis_key = stored(if cid_row == bpid {
                                    m.id.clone()
                                } else {
                                    format!("{cid_row}:{}", m.id)
                                });
                                let disabled = move || {
                                    s.mode_locked()
                                        || !s.prefs.with(|p| p.asr_keys.contains(&cid_item.get()))
                                };
                                let checked = move || {
                                    let k = vis_key.get();
                                    s.prefs.with(|p| {
                                        p.asr_visibility
                                            .get(&k)
                                            .copied()
                                            .or(m.shown_by_default)
                                            .unwrap_or(true)
                                    })
                                };
                                let price = asr_price(&m.id);
                                view()
                                    .flex_row()
                                    .items_center()
                                    .min_h(px(42.))
                                    .gap(px(10.))
                                    .mx(px(-8.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .hover(move |v| v.bg(t.hover_bg()))
                                    .opacity(move || if disabled() { 0.5_f32 } else { 1. })
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .gap(px(1.))
                                            .child(
                                                line(&m.label, 13.5, t.fg)
                                                    .truncate()
                                                    .tooltip(tip(&m.label)),
                                            )
                                            .when(m.label != m.id, |v| {
                                                v.child(
                                                    text(m.id.clone())
                                                        .font_family(MONO_FONT)
                                                        .text_size(px(11.))
                                                        .text_color(rgb(t.faint))
                                                        .truncate(),
                                                )
                                            }),
                                    )
                                    .when(price.is_some(), |v| v.child(price_badge(price)))
                                    .child(mode_badge(m.category == "realtime"))
                                    .child(
                                        switch(&m.label, checked, move || {
                                            if !untracked(disabled) {
                                                let next = !untracked(checked);
                                                let k = vis_key.get();
                                                s.prefs.update(|p| {
                                                    p.asr_visibility.insert(k.clone(), next);
                                                });
                                                if !next
                                                    && query.with_untracked(|v| v.trim().is_empty())
                                                {
                                                    let undo_k = k;
                                                    s.show_toast_with_action(
                                                        format!("已隐藏 {}", m.label),
                                                        crate::state::ToastTone::Info,
                                                        "撤销",
                                                        move || {
                                                            let kk = undo_k.clone();
                                                            s.update_models(|p| {
                                                                p.asr_visibility.insert(kk, true);
                                                                p.sync_provider_services();
                                                            });
                                                        },
                                                    );
                                                }
                                            }
                                        })
                                        .disabled(disabled),
                                    )
                            }))
                        }))
                })
            })
            .child(llm_group(s, cid, adapter, is_acp, query))
    }))
}

pub fn llm_picker_dialog(s: Studio) -> View {
    let t = theme();
    let query = signal(String::new());
    let filter = signal(0usize); // 0 = 未显示, 1 = 全部
    let pid_sig = computed(move || s.llm_picker_provider.get());

    effect(move || {
        let Some(pid) = pid_sig.get() else {
            return;
        };
        query.set(String::new());
        let has_hidden = s.prefs.with_untracked(|p| {
            let (adapter, is_acp) = provider_meta(p, &pid);
            provider_llm_entries(p, &pid, &adapter, is_acp)
                .iter()
                .any(|e| !is_llm_shown(p, &pid, e))
        });
        filter.set(usize::from(!has_hidden));
    });

    view().flex_1().min_h(px(0.)).child(dynamic(move || {
        let Some(pid) = pid_sig.get() else {
            return view();
        };
        let (adapter, is_acp) = s.prefs.with(|p| provider_meta(p, &pid));
        let entries = s
            .prefs
            .with(|p| provider_llm_entries(p, &pid, &adapter, is_acp));
        let hidden_n = entries
            .iter()
            .filter(|e| s.prefs.with(|p| !is_llm_shown(p, &pid, e)))
            .count();
        let total_n = entries.len();
        let q = query.get();
        let trimmed = q.trim().to_owned();
        let exact_exists = !trimmed.is_empty()
            && entries.iter().any(|e| {
                e.id.eq_ignore_ascii_case(&trimmed) || e.label.eq_ignore_ascii_case(&trimmed)
            });
        let pid_add = stored(pid.clone());
        let add_manual = move || {
            let raw = query.get_untracked();
            let name = raw.trim().to_owned();
            if name.is_empty() {
                return;
            }
            let target_pid = pid_add.get();
            s.prefs.update(|p| {
                let list = p.provider_models.entry(target_pid.clone()).or_default();
                if !list.iter().any(|item| item == &name) {
                    list.push(name.clone());
                }
                let key = application::Preferences::llm_visibility_key(&target_pid, &name);
                p.asr_visibility.insert(key, true);
                p.sync_provider_services();
            });
            query.set(String::new());
        };
        let which = filter.get();
        let filtered: Vec<LlmEntry> = entries
            .into_iter()
            .filter(|e| {
                let shown = s.prefs.with(|p| is_llm_shown(p, &pid, e));
                (which == 1 || !shown) && matches_query(&q, &e.label, &e.id)
            })
            .collect();

        view()
            .flex_1()
            .min_h(px(0.))
            .child(
                view()
                    .px(px(20.))
                    .py(px(12.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                view()
                                    .relative()
                                    .justify_center()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        editor(
                                            "搜索或输入模型 ID",
                                            "搜索预设/远端模型，或输入自定义模型 ID…",
                                            32.,
                                            move || query.get(),
                                            move |v| query.set(v.into()),
                                        )
                                        .text_size(px(13.))
                                        .pl(px(34.))
                                        .w_full()
                                        .on_submit(move |_: &str| {
                                            if !exact_exists {
                                                add_manual()
                                            }
                                        }),
                                    )
                                    .child(
                                        view()
                                            .absolute()
                                            .left(px(10.))
                                            .pointer_events(PointerEvents::None)
                                            .child(glyph(
                                                "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                                                t.faint,
                                                15.,
                                            )),
                                    ),
                            )
                            .child(fitted_segments(
                                &[&format!("未显示 {hidden_n}"), &format!("全部 {total_n}")],
                                move || filter.get(),
                                move |i| filter.set(i),
                            )),
                    )
                    .when(!trimmed.is_empty() && !exact_exists, |v| {
                        let add_click = add_manual.clone();
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.line))
                                .bg(t.surface_bg())
                                .px(px(12.))
                                .py(px(8.))
                                .child(
                                    line(format!("未在列表中找到，可手动添加 {trimmed}"), 12., t.fg)
                                        .min_w(px(0.))
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(
                                    action("添加并启用", add_click)
                                        .px(px(6.))
                                        .child(
                                            line("添加并启用", 12., t.accent)
                                                .font_weight(FontWeight::MEDIUM),
                                        ),
                                ),
                        )
                    }),
            )
            .child(scroll_fade(
                s.preview,
                view().px(px(20.)).py(px(10.)).child(if filtered.is_empty() {
                    let msg = if which == 0 && trimmed.is_empty() {
                        "所有模型均已开启，可直接输入模型 ID 手动添加"
                    } else {
                        "没有匹配的模型"
                    };
                    view()
                        .py(px(28.))
                        .items_center()
                        .child(line(msg, 12.5, t.subtle))
                } else {
                    view().children(filtered.into_iter().map(move |entry| {
                        let pid_item = pid.clone();
                        let mid = entry.id.clone();
                        let shown = s.prefs.with(|p| is_llm_shown(p, &pid_item, &entry));
                        let price = (!is_acp).then(|| llm_price(&adapter, &entry.id)).flatten();
                        view()
                            .flex_row()
                            .items_center()
                            .min_h(px(44.))
                            .gap(px(10.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .hover(move |v| v.bg(t.hover_bg()))
                            .child(
                                view()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .gap(px(1.))
                                    .child(line(&entry.label, 13., t.fg).truncate())
                                    .when(entry.label != entry.id, |v| {
                                        v.child(
                                            text(entry.id.clone())
                                                .font_family(MONO_FONT)
                                                .text_size(px(11.))
                                                .text_color(rgb(t.faint))
                                                .truncate(),
                                        )
                                    }),
                            )
                            .when(price.is_some(), |v| v.child(price_badge(price)))
                            .child({
                                switch(&entry.label, move || shown, move || {
                                    let key =
                                        application::Preferences::llm_visibility_key(&pid_item, &mid);
                                    s.update_models(|p| {
                                        p.asr_visibility.insert(key, !shown);
                                        p.sync_provider_services();
                                    });
                                })
                            })
                    }))
                }),
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(20.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(if !is_acp {
                        line("每百万 token 输入 / 输出", 12., t.subtle)
                    } else {
                        line("", 12., t.subtle)
                    })
                    .child(
                        button("完成", true, move || {
                            s.llm_picker_provider.set(None);
                            s.modal.set(None);
                        })
                        .h(px(26.)),
                    ),
            )
    }))
}

pub fn is_removable_builtin(id: &str) -> bool {
    matches!(
        id,
        "llm-deepseek" | "llm-mimo" | "llm-bigmodel" | "llm-minimax" | "llm-gemini"
    )
}

pub fn remove_provider_dialog(s: Studio) -> View {
    let t = theme();
    view().gap(px(18.)).child(dynamic(move || {
        let Some(cid) = s.pending_remove_provider.get() else {
            return view();
        };
        let is_builtin = is_removable_builtin(&cid);
        let name = if is_builtin {
            cloud::PROVIDERS
                .iter()
                .find(|(id, _)| *id == cid)
                .map(|(_, label)| (*label).to_owned())
                .unwrap_or_else(|| "此供应商".into())
        } else {
            s.prefs.with(|p| {
                p.custom_providers
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.display_name.clone())
                    .unwrap_or_else(|| "此供应商".into())
            })
        };
        let cid_confirm = cid.clone();
        let prompt = if is_builtin {
            format!("确定移除“{name}”吗？移除后将从模型来源隐藏（已保存的凭据会保留，可随时重新添加）。")
        } else {
            format!("确定删除“{name}”吗？已保存的配置会一并移除。")
        };
        view()
            .child(
                view().px(px(20.)).py(px(16.)).child(
                    line(prompt, 13.5, t.subtle)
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
                    .child(danger_hover_button(
                        if is_builtin { "移除" } else { "删除" },
                        move || {
                            if is_builtin {
                                s.update_models(|p| {
                                    if !p.hidden_builtin_providers.iter().any(|h| h == &cid_confirm) {
                                        p.hidden_builtin_providers.push(cid_confirm.clone());
                                    }
                                    p.sync_provider_services();
                                });
                                if cid_confirm == "bailian" {
                                    crate::lexicon_panel::invalidate_binding(s, false);
                                }
                                if s.page.get_untracked() == Page::Models {
                                    s.tab.set(0);
                                }
                                s.message
                                    .set("已移除该供应商（凭据已保留，可随时重新添加）".into());
                            } else {
                                if !s.preview && !s.can_save.get_untracked() {
                                    s.message
                                        .set("偏好不可保存，未删除自定义供应商与凭据".into());
                                    s.pending_remove_provider.set(None);
                                    s.modal.set(None);
                                    return;
                                }
                                let removed_cp = s.prefs.with_untracked(|p| {
                                    p.custom_providers
                                        .iter()
                                        .find(|c| c.id == cid_confirm)
                                        .cloned()
                                });
                                let is_acp = removed_cp
                                    .as_ref()
                                    .is_some_and(|cp| cp.is_acp());
                                let is_custom_bailian = removed_cp.as_ref().is_some_and(|cp| {
                                    !cp.is_acp()
                                        && matches!(cp.adapter(), "bailian" | "sdk:bailian")
                                });
                                s.update_models(|p| {
                                    remove_custom_provider_state(p, &cid_confirm);
                                });
                                if is_custom_bailian {
                                    crate::lexicon_panel::invalidate_binding(s, false);
                                }
                                if !s.preview
                                    && s.can_save.get_untracked()
                                    && let Some(cp) = removed_cp.as_ref().filter(|c| !c.is_acp())
                                {
                                    cleanup_custom_provider_credentials(services::directory(), cp);
                                }
                                if is_acp {
                                    cloud::acp_invalidate_provider(&cid_confirm);
                                }
                                s.message.set("已删除该供应商".into());
                                if s.active_custom_provider.get_untracked().as_deref()
                                    == Some(&cid_confirm)
                                {
                                    s.active_custom_provider.set(None);
                                    if s.page.get_untracked() == Page::Models
                                        && s.tab.get_untracked() == CUSTOM_TAB
                                    {
                                        s.tab.set(0);
                                    }
                                }
                            }
                            s.pending_remove_provider.set(None);
                            s.modal.set(None);
                        },
                    )
                    .h(px(26.)))
                    .child(
                        cancel_primary_button("取消", !s.preview, move || {
                            s.pending_remove_provider.set(None);
                            s.modal.set(None);
                        })
                        .h(px(26.)),
                    ),
            )
    }))
}

fn remove_custom_provider_state(p: &mut application::Preferences, cid: &str) {
    p.custom_providers.retain(|c| c.id != cid);
    p.provider_models.remove(cid);
    p.remote_llm_models.remove(cid);
    p.remote_missing_models.remove(cid);
    p.models_fetched_at.remove(cid);
    p.models_attempted_at.remove(cid);
    p.provider_config.remove(cid);
    p.asr_keys.remove(cid);
    p.revoke_vision_consent_for_provider(cid);
    let llm_prefix = format!("llm:{cid}:");
    let asr_prefix = format!("{cid}:");
    p.asr_visibility
        .retain(|k, _| !k.starts_with(&llm_prefix) && !k.starts_with(&asr_prefix));
    p.llm_thinking.retain(|k, _| !k.starts_with(&llm_prefix));
    p.sync_provider_services();
}

fn cleanup_custom_provider_credentials(
    dir: Option<std::path::PathBuf>,
    cp: &application::CustomProvider,
) {
    let primary = services::custom_provider_account(cp);
    let _ = services::delete_credential_only(dir.clone(), &primary);
    let raw_trimmed = cp.endpoint.trim();
    if !raw_trimmed.is_empty() {
        let raw_acc = services::custom_endpoint_account(&cp.id, raw_trimmed);
        if raw_acc != primary {
            let _ = services::delete_credential_only(dir.clone(), &raw_acc);
        }
    }
    let id_acc = cloud::account(&cp.id);
    if id_acc != primary {
        let _ = services::delete_credential_only(dir, &id_acc);
    }
}

pub(crate) fn provider_meta(p: &application::Preferences, pid: &str) -> (String, bool) {
    if let Some(cp) = p.custom_providers.iter().find(|c| c.id == pid) {
        return (cp.adapter().to_owned(), cp.is_acp());
    }
    (
        services::provider_adapter(pid).unwrap_or(pid).to_owned(),
        false,
    )
}

pub(crate) fn provider_display_name(p: &application::Preferences, pid: &str) -> String {
    if let Some((_, name)) = PROVIDERS.iter().find(|(id, _)| *id == pid) {
        return (*name).to_owned();
    }
    p.custom_providers
        .iter()
        .find(|c| c.id == pid)
        .map(|c| c.display_name.clone())
        .unwrap_or_else(|| pid.to_owned())
}

pub fn directory(s: Studio) -> View {
    view()
        .child(group("模型来源").pt(px(0.)))
        .children(
            PROVIDERS
                .into_iter()
                .enumerate()
                .map(move |(i, (_, name))| {
                    row(
                        name,
                        button("配置", false, move || {
                            s.modal.set(Some((Page::Models, FIRST + i)))
                        }),
                    )
                }),
        )
}

pub fn brand(id: &str, size: f32) -> View {
    static ICONS: LazyLock<HashMap<String, [String; 2]>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/providers.json")))
            .expect("SDK 供应商图标")
    });
    let raw = id.trim().to_ascii_lowercase();
    let stripped = raw
        .strip_prefix("plugin:")
        .or_else(|| raw.strip_prefix("builtin:"))
        .or_else(|| raw.strip_prefix("sdk:"))
        .unwrap_or(&raw);
    let stripped = stripped.strip_prefix("official.").unwrap_or(stripped);
    let is_dark = dark();
    let v = view().size(px(size)).flex_none();

    if stripped == "local"
        || stripped.starts_with("local-")
        || stripped.starts_with("model-pack:")
        || stripped == "paraformer"
        || stripped == "sensevoice"
        || stripped == "apple"
        || stripped == "apple-speech"
    {
        let (top, bottom, slot, led) = if is_dark {
            ("#71717A", "#52525B", "#27272A", "#34D399")
        } else {
            ("#334155", "#1E293B", "#64748B", "#10B981")
        };
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2.5" y="4" width="19" height="7" rx="2.3" fill="{top}"/><rect x="5.4" y="6.6" width="5.2" height="1.8" rx="0.9" fill="{slot}"/><circle cx="17.5" cy="7.5" r="1.35" fill="{led}"/><rect x="2.5" y="13" width="19" height="7" rx="2.3" fill="{bottom}"/><rect x="5.4" y="15.6" width="5.2" height="1.8" rx="0.9" fill="{slot}"/><circle cx="17.5" cy="16.5" r="1.35" fill="{led}"/></svg>"#
        );
        return v.child(svg(nsh_core::element::ImageSrc::svg_markup(&markup)).size(px(size)));
    }

    let lookup = if let Some(rest) = stripped.strip_prefix("llm:") {
        format!("llm-{}", rest.split('-').next().unwrap_or(rest))
    } else if let Some(rest) = stripped.strip_prefix("llm-") {
        let base = if rest.starts_with("open_router") {
            "open_router"
        } else {
            rest.split('-').next().unwrap_or(rest)
        };
        format!("llm-{base}")
    } else if let Some(rest) = stripped.strip_prefix("acp:").or_else(|| stripped.strip_prefix("acp-")) {
        let head = rest.split('-').next().unwrap_or(rest);
        match head {
            "codex" => "acp:codex".into(),
            "claude" => "acp:claude".into(),
            "antigravity" | "agy" => "acp:antigravity".into(),
            _ => "acp:custom".into(),
        }
    } else {
        stripped.to_owned()
    };

    if let Some(pair) = ICONS
        .get(&lookup)
        .or_else(|| lookup.strip_prefix("llm-").and_then(|k| ICONS.get(k)))
    {
        v.child(
            svg(nsh_core::element::ImageSrc::svg_markup(
                &pair[usize::from(is_dark)],
            ))
            .size(px(size)),
        )
    } else if lookup.starts_with("teleai") || lookup.starts_with("xingchen") {
        let (wing, stem, star, fold) = if is_dark {
            ("#3061EC", "#3164F0", "#5856F5", "#549DFF")
        } else {
            ("#224ED6", "#2350DA", "#4042E2", "#3983FA")
        };
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M14.34 2.19C11.07 2.19 8.43 4.78 8.43 7.99C8.43 8.69 8.55 9.37 8.79 9.99C8.75 9.89 8.73 9.79 8.73 9.68C8.73 9.19 9.14 8.79 9.64 8.79C9.76 8.79 9.88 8.82 9.98 8.86C11.83 9.7 13.82 10.12 15.82 10.12C17.54 10.12 19.09 9.55 20.21 8.62C21.31 7.71 22 6.44 22 5.05C22 3.47 20.69 2.19 19.08 2.19H14.34Z" fill="{wing}"/><path d="M2.9 2.19C2.4 2.19 2 2.58 2 3.07V18.95C2 20.53 3.31 21.81 4.92 21.81C6.35 21.81 7.64 21.13 8.57 20.04C9.51 18.94 10.09 17.42 10.09 15.75C10.09 13.98 9.74 12.2 9.03 10.54C8.97 10.38 8.89 10.22 8.82 10.06C8.81 10.04 8.8 10.02 8.79 10C8.56 9.37 8.43 8.69 8.43 7.98C8.43 4.78 11.07 2.19 14.34 2.19H2.9Z" fill="{stem}"/><path d="M10.59 10.84C12.41 13.44 12.65 16.75 11.27 19.52C11.08 19.9 10.86 20.28 10.61 20.63C10.51 20.77 10.69 20.95 10.83 20.85C11.65 20.3 12.54 19.9 13.46 19.65C13.91 19.53 14.36 19.45 14.82 19.4C17.1 18.73 18.89 16.95 19.56 14.71C19.61 14.28 19.69 13.87 19.8 13.45C20.05 12.54 20.45 11.66 21.01 10.86C21.11 10.72 20.94 10.55 20.79 10.64C20.43 10.88 20.05 11.1 19.67 11.28C16.85 12.61 13.47 12.39 10.81 10.62C10.78 10.6 10.75 10.59 10.72 10.59C10.61 10.59 10.51 10.73 10.59 10.84Z" fill="{star}"/><path d="M14.81 19.4C16.88 19.17 19.02 19.66 20.82 20.88C20.96 20.97 21.14 20.8 21.04 20.66C19.81 18.87 19.31 16.76 19.55 14.71C18.89 16.96 17.1 18.73 14.81 19.4Z" fill="{fold}"/></svg>"#
        );
        v.child(svg(nsh_core::element::ImageSrc::svg_markup(&markup)).size(px(size)))
    } else if lookup.starts_with("xfyun") || lookup.starts_with("iflytek") || lookup.starts_with("xunfei") {
        let fill = if is_dark { "#458DFF" } else { "#3580FF" };
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><g transform="translate(1.5 1.5) scale(0.875)"><path fill-rule="evenodd" clip-rule="evenodd" d="M20.713 6.655c-.414-1.426-1.748-2.472-3.357-2.472a3.62 3.62 0 00-1.7.423C14.62 3.046 12.804 2 10.735 2 7.77 2 5.31 4.16 4.943 6.944 2.138 7.39 0 9.728 0 12.58c0 3.14 2.62 5.68 5.862 5.68 1.61 0 3.08-.646 4.138-1.671.276-.267.529-.557.736-.89a5.02 5.02 0 01-.713.845 8.998 8.998 0 00-1.77 5.39V22a16.682 16.682 0 018.666-2.717h.046c3.035 0 5.633-1.871 6.621-4.499A6.599 6.599 0 0024 12.445c0-2.427-1.31-4.565-3.287-5.79zM6.966 12.869a.836.836 0 01-.851.824.81.81 0 01-.805-.824v-2.183a.81.81 0 01.805-.824c.46 0 .85.379.85.824v2.183zm3.011 1.069a.86.86 0 01-.874.846.86.86 0 01-.873-.846v-4.9a.86.86 0 01.873-.846.86.86 0 01.874.846v4.9zm3.104-1.047c0 .445-.414.824-.874.824s-.85-.379-.85-.824v-2.227c0-.446.367-.824.85-.824.46 0 .873.378.873.824v2.227zm3.149 1.069a.86.86 0 01-.874.846.86.86 0 01-.873-.846v-4.9a.86.86 0 01.873-.846.86.86 0 01.874.846v4.9zm3.08-1.091a.836.836 0 01-.85.824.81.81 0 01-.805-.824v-2.183a.81.81 0 01.805-.824c.46 0 .85.379.85.824v2.183z" fill="{fill}"/></g></svg>"#
        );
        v.child(svg(nsh_core::element::ImageSrc::svg_markup(&markup)).size(px(size)))
    } else if lookup.starts_with("acp:antigravity") || lookup == "antigravity" || lookup == "agy" {
        let blue = if is_dark { "#4C96FF" } else { "#3186FF" };
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><g transform="translate(1.8 1.8) scale(0.85)"><path d="M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z" fill="{blue}"/></g></svg>"#
        );
        v.child(svg(nsh_core::element::ImageSrc::svg_markup(&markup)).size(px(size)))
    } else if lookup.starts_with("acp:") || lookup == "acp-agent" {
        let (bg, stroke) = if is_dark {
            ("#52525B", "#F4F4F5")
        } else {
            ("#1E293B", "#F8FAFC")
        };
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="3.2" fill="{bg}"/><path d="M7.2 9.3l3.1 2.7-3.1 2.7M12.5 14.8h4.3" stroke="{stroke}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        v.child(svg(nsh_core::element::ImageSrc::svg_markup(&markup)).size(px(size)))
    } else if lookup.starts_with("llm-open_router")
        || lookup.starts_with("llm-custom")
        || lookup == "open_router"
        || lookup == "custom"
    {
        v.child(glyph(
            "M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z",
            theme().subtle,
            size,
        ))
    } else {
        v.child(glyph(
            "M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z",
            theme().subtle,
            size,
        ))
    }
}

fn advanced(s: Studio) -> View {
    let t = theme();
    let open = signal(false);
    let noise = signal(s.prefs.with_untracked(|p| {
        p.bailian
            .speech_noise_threshold
            .map(|n| n.to_string())
            .unwrap_or_default()
    }));
    let apply = move || {
        let value = noise.get_untracked();
        let value = if value.trim().is_empty() {
            None
        } else if let Some(n) = value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| (-1.0..=1.0).contains(n))
        {
            Some(n)
        } else {
            s.message.set("噪声阈值须在 -1 到 1 之间，或留空".into());
            noise.set(s.prefs.with_untracked(|p| {
                p.bailian
                    .speech_noise_threshold
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            }));
            return;
        };
        s.prefs.update(|p| p.bailian.speech_noise_threshold = value);
    };
    let semantic = move || s.prefs.with(|p| p.bailian.semantic_punctuation_enabled);
    view()
        .mt(px(32.))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            action("识别高级设置", move || open.update(|v| *v = !*v))
                .h(px(44.))
                .px(px(0.))
                .justify_between()
                .child(line("识别高级设置", 13., t.fg))
                .child(dynamic(move || {
                    view().child(glyph(
                        if open.get() {
                            "M6 15l6-6 6 6"
                        } else {
                            "M6 9l6 6 6-6"
                        },
                        t.muted,
                        14.,
                    ))
                })),
        )
        .child(when(
            move || open.get(),
            move || {
                slide(
                    view()
                        .child(
                            row(
                                "语种提示",
                                view().flex_row().gap(px(12.)).children(
                                    [("zh", "中文"), ("en", "英文"), ("ja", "日文")].map(
                                        move |(code, name)| {
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .child(checkbox(
                                                    name,
                                                    move || {
                                                        s.prefs.with(|p| {
                                                            p.bailian
                                                                .language_hints
                                                                .iter()
                                                                .any(|v| v == code)
                                                        })
                                                    },
                                                    move || {
                                                        s.prefs.update(|p| {
                                                            let hints =
                                                                &mut p.bailian.language_hints;
                                                            if hints.iter().any(|v| v == code) {
                                                                hints.retain(|v| v != code)
                                                            } else {
                                                                hints.push(code.into())
                                                            }
                                                        })
                                                    },
                                                ))
                                                .child(line(name, 13., t.fg))
                                        },
                                    ),
                                ),
                            )
                            .tooltip(tip("勾选主要使用的语种可提升识别准确度；不选则自动检测。")),
                        )
                        .child(
                            toggle("语义断句", semantic, move || {
                                s.prefs.update(|p| {
                                    p.bailian.semantic_punctuation_enabled =
                                        !p.bailian.semantic_punctuation_enabled
                                })
                            })
                            .tooltip(tip("开启后由语义模型判断断句，更自然但会略增延迟；关闭则按静音时长切句。")),
                        )
                        .child(
                            panels::slider(
                                "最大静音时长",
                                (200, 6000, 100),
                                1300,
                                move || {
                                    s.prefs.with(|p| {
                                        p.bailian.max_sentence_silence.unwrap_or(1300) as i32
                                    })
                                },
                                move |v| {
                                    s.prefs.update(|p| {
                                        p.bailian.max_sentence_silence = Some(v as u32)
                                    })
                                },
                                1,
                                |v| format!("{v} ms"),
                            )
                            .tooltip(tip("静音超过此时长后自动断句（200～6000 ms，默认 1300 ms）。")),
                        )
                        .child(
                            row(
                                "多阈值模式",
                                switch(
                                    "多阈值模式",
                                    move || {
                                        s.prefs.with(|p| p.bailian.multi_threshold_mode_enabled)
                                    },
                                    move || {
                                        s.prefs.update(|p| {
                                            p.bailian.multi_threshold_mode_enabled =
                                                !p.bailian.multi_threshold_mode_enabled
                                        })
                                    },
                                )
                                .disabled(semantic),
                            )
                            .tooltip(tip("防止静音判停过早切断长句；仅关闭语义断句时生效。"))
                            .opacity(move || if semantic() { 0.5_f32 } else { 1. }),
                        )
                        .child(
                            toggle(
                                "心跳保活",
                                move || s.prefs.with(|p| p.bailian.heartbeat),
                                move || {
                                    s.prefs
                                        .update(|p| p.bailian.heartbeat = !p.bailian.heartbeat)
                                },
                            )
                            .tooltip(tip("长时间无声时保持连接不断开，避免重复重连（可能持续计费）。")),
                        )
                        .child(
                            row(
                                "噪声阈值",
                                editor(
                                    "噪声阈值",
                                    "",
                                    32.,
                                    move || noise.get(),
                                    move |v| noise.set(v.into()),
                                )
                                .w(px(128.))
                                .on_blur(apply),
                            )
                            .tooltip(tip("范围 -1.0 至 1.0，数值越高越容易将低声判为静音；留空使用默认值。")),
                        ),
                    -6.,
                    true,
                    180.,
                )
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_bailian_key_clears_stale_cloud_vocabulary_ids() {
        let mut p = application::Preferences::default();
        p.bailian_vocab_ids
            .insert("fun-asr-realtime".into(), "old-vocab-1".into());
        apply_secret_saved(&mut p, "volcengine");
        assert_eq!(p.bailian_vocab_ids.len(), 1);
        apply_secret_saved(&mut p, "bailian");
        assert!(p.bailian_vocab_ids.is_empty());
        assert!(p.asr_keys.contains("bailian"));
        assert!(
            p.services
                .iter()
                .any(|s| s.provider_id.as_deref() == Some("bailian")),
            "保存百炼 Key 后应自动同步百炼推荐大模型"
        );
    }

    #[test]
    fn sdk_pricing_and_recommended_catalog_load_expected_entries() {
        assert!(asr_price("seed-asr-realtime-2.0").is_some());
        assert!(translation_price("qwen-mt-flash").is_some());
        assert!(llm_price("bailian", "qwen3.8-flash").is_some());
        assert!(!recommended_llm_models("volcengine").is_empty());
        assert!(
            recommended_llm_models("deepseek")
                .iter()
                .any(|m| m.id == "deepseek-flash")
        );
        assert!(
            !recommended_llm_models("deepseek")
                .iter()
                .any(|m| m.id == "custom-model-xyz")
        );
    }

    #[test]
    fn merge_remote_models_tracks_and_clears_removed_models() {
        let mut p = application::Preferences::default();
        let pid = "llm-deepseek";
        p.remote_llm_models
            .insert(pid.into(), vec!["m-keep".into(), "m-gone".into()]);
        p.asr_visibility.insert(
            application::Preferences::llm_visibility_key(pid, "m-gone"),
            true,
        );
        merge_remote_models_in_prefs(&mut p, pid, vec!["m-keep".into(), "m-new".into()]);
        assert!(
            p.remote_missing_models
                .get(pid)
                .is_some_and(|m| m.iter().any(|x| x == "m-gone") && !m.iter().any(|x| x == "m-keep"))
        );
        merge_remote_models_in_prefs(&mut p, pid, vec!["m-keep".into(), "m-gone".into()]);
        assert!(!p.remote_missing_models.contains_key(pid));
    }

    #[test]
    fn acp_probe_transient_error_preserves_bound_models_and_routes() {
        let mut p = application::Preferences::default();
        p.custom_providers.push(application::CustomProvider {
            id: "acp-codex-1".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            keep_loaded: true,
            acp: Some(application::AcpSnapshot {
                ready: true,
                models: vec![cloud::wire::AcpModelInfo {
                    id: "gpt-5.3-codex".into(),
                    label: "GPT-5.3 Codex".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        });
        p.sync_provider_services();
        let svc_id = p.services[0].id.clone();
        p.selection
            .routes
            .insert(services::DEFAULT_MODEL.into(), svc_id.clone());

        // 探测超时或瞬时失败：仅写入 last_error，保留已绑定 models 与 services/路由。
        apply_acp_probe_error(&mut p, "acp-codex-1", "ACP Agent 连接探测超时");
        let snap = p.custom_providers[0].acp.as_ref().unwrap();
        assert!(snap.ready);
        assert_eq!(snap.models.len(), 1);
        assert_eq!(snap.last_error, "ACP Agent 连接探测超时");
        assert_eq!(p.default_service().map(|s| s.id.as_str()), Some(svc_id.as_str()));

        // 空模型的非就绪探测回报也不抹除既有模型与路由。
        let synced = apply_acp_probe_reply(
            &mut p,
            "acp-codex-1",
            cloud::wire::AcpProbeInfo {
                ready: false,
                last_error: "临时网络异常".into(),
                ..Default::default()
            },
            1234,
        );
        assert!(!synced);
        let snap2 = p.custom_providers[0].acp.as_ref().unwrap();
        assert!(snap2.ready);
        assert_eq!(snap2.models.len(), 1);
        assert_eq!(snap2.last_error, "临时网络异常");
        assert_eq!(p.default_service().map(|s| s.id.as_str()), Some(svc_id.as_str()));
    }

    #[test]
    fn custom_provider_deletion_cleans_asr_visibility_and_vault_secret() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-rm-custom-provider-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cp = application::CustomProvider {
            id: "llm-deepseek-extra1".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek 代理".into(),
            endpoint: "https://ds-proxy.example.org/v1".into(),
            ..Default::default()
        };
        let acc = services::custom_provider_account(&cp);
        services::save_credential_only(dir.clone(), &acc, "sk-orphan").unwrap();
        assert_eq!(
            services::credential(Some(dir.clone()), &acc).unwrap(),
            Some("sk-orphan".into())
        );

        let mut p = application::Preferences::default();
        p.custom_providers.push(cp.clone());
        p.asr_keys.insert(cp.id.clone());
        p.asr_visibility
            .insert(format!("{}:deepseek-asr", cp.id), false);
        p.asr_visibility.insert(
            application::Preferences::llm_visibility_key(&cp.id, "deepseek-flash"),
            true,
        );
        p.asr_visibility.insert("other-provider:m1".into(), true);

        remove_custom_provider_state(&mut p, &cp.id);
        cleanup_custom_provider_credentials(Some(dir.clone()), &cp);

        assert!(!p.asr_visibility.contains_key(&format!("{}:deepseek-asr", cp.id)));
        assert!(!p
            .asr_visibility
            .contains_key(&application::Preferences::llm_visibility_key(
                &cp.id,
                "deepseek-flash",
            )));
        assert!(p.asr_visibility.contains_key("other-provider:m1"));
        assert_eq!(services::credential(Some(dir.clone()), &acc).unwrap(), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_secret_saved_clears_base_provider_models_attempted_at() {
        let mut p = application::Preferences::default();
        p.models_attempted_at.insert("volcengine".into(), 12345);
        p.models_attempted_at.insert("llm-deepseek".into(), 67890);
        p.hidden_builtin_providers.push("llm-deepseek".into());

        apply_secret_saved(&mut p, "volcengine:arkApiKey");
        assert!(!p.models_attempted_at.contains_key("volcengine"));

        apply_secret_saved(&mut p, "llm-deepseek");
        assert!(!p.models_attempted_at.contains_key("llm-deepseek"));
        assert!(!p.hidden_builtin_providers.iter().any(|h| h == "llm-deepseek"));
    }

    #[test]
    fn shared_plugin_models_surfaces_asr_and_translation_on_parent_provider() {
        let mut p = application::Preferences::default();
        p.extensions.push(cloud::wire::Extension {
            id: "ext-bailian-extra".into(),
            digest: "abc".into(),
            provider: "ext-bailian-extra".into(),
            display_name: "百炼扩展".into(),
            credential_provider: Some("bailian".into()),
            models: vec![
                cloud::wire::ExtensionModel {
                    id: "ext-asr-1".into(),
                    label: "扩展语音识别".into(),
                    category: "realtime".into(),
                    scenes: vec!["dictation".into()],
                    supports_alignment_timestamps: false,
                },
                cloud::wire::ExtensionModel {
                    id: "ext-mt-1".into(),
                    label: "扩展翻译".into(),
                    category: "translation".into(),
                    scenes: vec![],
                    supports_alignment_timestamps: false,
                },
            ],
            ..Default::default()
        });
        let asr = shared_plugin_models(&p, "bailian", is_asr_category);
        assert_eq!(asr.len(), 1);
        assert_eq!(asr[0].0, "ext-asr-1");
        let mt = shared_plugin_models(&p, "bailian", |c| c == "translation");
        assert_eq!(mt.len(), 1);
        assert_eq!(mt[0].0, "ext-mt-1");
    }
}
