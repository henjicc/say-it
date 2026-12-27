use super::*;
use crate::{application::Service, correction::has_sensitive_content, engine, services};
use serde_json::{Value, json};

include!("../../src-tauri/src/application/learning/summary.rs");

#[derive(Clone, PartialEq, Default)]
pub(crate) struct Evidence {
    pairs: Vec<(String, String, String, String)>,
    pub(super) entries: usize,
    pub(super) samples: usize,
}
impl Evidence {
    #[cfg(test)]
    pub(super) fn collect(records: &[Record], learned: &[LearnedRule]) -> Self {
        Self::collect_from(records, learned, 3650)
    }
    pub(super) fn collect_from(
        records: &[Record],
        learned: &[LearnedRule],
        retention_days: u32,
    ) -> Self {
        let cutoff = super::cutoff_ts(retention_days);
        let mut result = Self::default();
        let mut seen_records = std::collections::HashSet::new();
        let mut counted_entries = std::collections::HashSet::new();
        for rule in learned.iter().filter(|r| {
            r.active && !r.candidate && (r.effective_ts() <= 0 || r.effective_ts() >= cutoff)
        }) {
            let start = result.samples;
            for pair in &rule.pairs {
                if has_sensitive_content(&pair.0) || has_sensitive_content(&pair.1) {
                    continue;
                }
                result.samples += 1;
                if result.pairs.len() < MAX_SUMMARY_SAMPLES {
                    result.pairs.push((
                        pair.0.clone(),
                        pair.1.clone(),
                        rule.app_name.clone(),
                        "lexical".into(),
                    ))
                }
            }
            if result.samples > start {
                if let Some(rid) = rule.record_id {
                    seen_records.insert(rid);
                    counted_entries.insert((0, rid));
                } else {
                    counted_entries.insert((1, rule.id));
                }
            }
        }
        // 词对证据仅从 learned 读取；records 仅补充非词对的风格/标点改写样本，防止停用规则复活与双重计数。
        for item in records.iter().filter(|e| {
            !seen_records.contains(&e.id)
                && e.learning == Learning::Active
                && e.pairs.is_empty()
                && e.is_learnable_kind()
                && e.status == "已完成"
                && (e.created_at <= 0 || e.created_at >= cutoff)
        }) {
            if !item.original.is_empty()
                && item.original != item.text
                && !has_sensitive_content(&item.original)
                && !has_sensitive_content(&item.text)
            {
                result.samples += 1;
                if result.pairs.len() < MAX_SUMMARY_SAMPLES {
                    result.pairs.push((
                        item.original.clone(),
                        item.text.clone(),
                        item.app_name.clone(),
                        if item.correction_kind.is_empty() {
                            "style".into()
                        } else {
                            item.correction_kind.clone()
                        },
                    ))
                }
                counted_entries.insert((0, item.id));
            }
        }
        result.entries = counted_entries.len();
        result
    }
    fn enough(&self) -> bool {
        self.entries >= SUMMARY_MIN_ENTRIES as usize && self.samples >= SUMMARY_MIN_SAMPLES as usize
    }
    fn prompt(&self) -> Result<String, String> {
        if !self.enough() {
            return Err("已确认的修改样本不足".into());
        }
        let samples = self
            .pairs
            .iter()
            .map(|(before, after, app, kind)| {
                json!({
                    "before": before,
                    "after": after,
                    "application": app,
                    "kind": kind,
                })
            })
            .collect::<Vec<_>>();
        preference_prompt(&samples)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub(super) draft: Signal<String>,
    pub(super) running: Signal<bool>,
    sender: Stored<tokio::sync::mpsc::UnboundedSender<(Evidence, Result<String, String>)>>,
}
impl Profile {
    pub(super) fn new(
        items: Signal<Vec<Record>>,
        learned: Signal<Vec<LearnedRule>>,
        prefs: Signal<crate::application::Preferences>,
        message: Signal<String>,
        initial_draft: String,
        writable: bool,
    ) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let profile = Self {
            sender: stored(tx),
            running: signal(false),
            draft: signal(initial_draft),
        };
        spawn(async move {
            while let Some((evidence, result)) = rx.recv().await {
                profile.running.set(false);
                let days = prefs.with_untracked(|p| p.history_prefs.learning_retention_days);
                let current = items.with_untracked(|v| {
                    learned.with_untracked(|l| Evidence::collect_from(v, l, days))
                });
                if current != evidence {
                    message.set("学习样本已变化，请重新生成偏好。".into());
                    continue;
                }
                match result {
                    Ok(summary) => {
                        if writable && let Some(dir) = super::history_dir() {
                            let _ = crate::history_db::save_expression_draft(&dir, &summary);
                        }
                        profile.draft.set(summary);
                    }
                    Err(e) => message.set(e),
                }
            }
        });
        profile
    }
    fn generate(self, s: Studio, service: Option<Service>, evidence: Evidence) {
        if s.preview || self.running.get_untracked() {
            return;
        }
        let days = s
            .prefs
            .with_untracked(|p| p.history_prefs.learning_retention_days);
        let valid_target = match &service {
            Some(svc) => s
                .prefs
                .with_untracked(|p| p.history && p.default_service() == Some(svc)),
            None => s.prefs.with_untracked(|p| p.history),
        };
        if !valid_target || s.history.evidence_untracked(days) != evidence {
            s.message.set("模型或学习样本已变化，请重新确认。".into());
            return;
        }
        let dir = services::directory();
        let prefs = s.prefs.get_untracked();
        let sender = self.sender.get();
        self.running.set(true);
        let worker = std::thread::Builder::new()
            .name("expression-summary".into())
            .spawn(move || {
                let result = (|| {
                    let prompt = evidence.prompt()?;
                    let never =
                        std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
                    let output = match service {
                        Some(svc) => engine::local_runtime()?.block_on(
                            services::complete_for_dictation(
                                &svc,
                                dir,
                                SUMMARY_INSTRUCTION,
                                &prompt,
                                &prefs,
                                &never,
                            ),
                        )?,
                        None => engine::complete_local_prompt(
                            &prefs,
                            SUMMARY_INSTRUCTION,
                            &prompt,
                            &never,
                        )?,
                    };
                    validate_preference_profile(&extract_json(&output)?, evidence.pairs.len())
                })();
                let _ = sender.send((evidence, result));
            });
        if let Err(e) = worker {
            self.running.set(false);
            s.message.set(e.to_string())
        }
    }
}

fn service_is_local_endpoint(svc: &Service) -> bool {
    let ep = svc.endpoint.trim();
    if ep.is_empty() {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(ep) else {
        return false;
    };
    matches!(
        url.host_str().map(str::to_ascii_lowercase).as_deref(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    )
}

fn save_expression(s: Studio, value: String) -> bool {
    if !s.can_save.get_untracked() || s.preview {
        s.message.set("本机偏好不可写，未更改表达偏好。".into());
        return false;
    }
    let mut prefs = s.prefs.get_untracked();
    prefs.expression = value;
    if let Err(error) = crate::settings::save(&prefs) {
        s.message.set(error);
        return false;
    }
    s.prefs.set(prefs);
    true
}

pub(super) fn panel(s: Studio) -> View {
    let t = theme();
    let profile = s.history.profile;
    #[cfg(windows)]
    let ask = s.preview && std::env::args_os().nth(11).is_some_and(|v| v == "evidence");
    #[cfg(not(windows))]
    let ask = false;
    let confirm = signal(ask);
    let evidence = computed(move || {
        let days = s.prefs.with(|p| p.history_prefs.learning_retention_days);
        s.history.evidence_tracked(days)
    });
    let active_panel = dynamic(move || {
        let active = s.prefs.with(|p| p.expression.clone());
        if active.is_empty() {
            return view();
        }
        view()
            .gap(px(8.))
            .flex_row()
            .items_center()
            .flex_wrap()
            .child(
                line(format!("当前表达偏好：{active}"), 13., t.fg)
                    .flex_1()
                    .min_w(px(0.)),
            )
    });
    let draft_panel = dynamic(move || {
        let draft = profile.draft.get();
        if draft.is_empty() {
            return view();
        }
        view()
            .gap(px(8.))
            .flex_row()
            .items_center()
            .flex_wrap()
            .child(
                line(format!("待确认偏好：{draft}"), 13., t.fg)
                    .flex_1()
                    .min_w(px(0.)),
            )
            .child(
                button("确认生效", true, move || {
                    if save_expression(s, draft.clone()) {
                        if s.history.writable && let Some(dir) = super::history_dir() {
                            let _ = crate::history_db::save_expression_draft(&dir, "");
                        }
                        profile.draft.set(String::new());
                    }
                })
                .tooltip(tip("确认后将作为表达偏好注入智能润色，清空历史或学习记忆时会一并清除。")),
            )
    });
    let generate = dynamic(move || {
        let enough = evidence.with(Evidence::enough);
        let running = profile.running.get();
        let local_mode = s
            .prefs
            .with(|p| p.execution == crate::application::ExecutionMode::Local);
        let local_llm_ready = s.prefs.with(|p| {
            s.available().local(p.local_model(None)) != crate::engine::Model::Missing
        });
        let cloud_model = (!local_mode)
            .then(|| s.prefs.with(|p| p.default_service().cloned()))
            .flatten();
        let has_model = cloud_model.is_some() || local_llm_ready;
        let enabled = s.prefs.with(|p| p.history) && (s.can_save.get() || s.preview) && has_model;
        let preparing = confirm.get();
        let request = secondary(
            if running {
                "正在生成…"
            } else {
                "生成表达偏好"
            },
            move || {
                if !has_model {
                    if s.try_go(Page::Models) {
                        s.tab.set(0)
                    }
                    s.message
                        .set("请先配置默认大模型或下载本地整理模型。".into());
                } else {
                    reveal();
                    confirm.set(true)
                }
            },
        )
        .disabled(!enough || !enabled || running || preparing);
        let body = view()
            .child(row("表达偏好", request))
            .when(!enough || !enabled, |v| {
                v.child(line(
                    if !s.can_save.get() && !s.preview {
                        "本机偏好不可写"
                    } else if !s.prefs.with(|p| p.history) {
                        "请先开启保留历史"
                    } else if !has_model {
                        "请先配置默认大模型或下载本地整理模型"
                    } else {
                        "需要至少 10 条有效证据，来自 5 次不同语音输入"
                    },
                    12.,
                    t.subtle,
                ))
            });
        if !(preparing && enabled && enough) {
            return body;
        }
        let samples = evidence.get();
        let is_local_custom = cloud_model.as_ref().is_some_and(service_is_local_endpoint);
        let notice = match &cloud_model {
            Some(model) if is_local_custom => format!(
                "将使用 {} 基于最近 {} 条修改证据总结你的表达偏好草稿（本地接口、不产生费用），生成后需你确认才会生效。",
                model.title(),
                samples.pairs.len()
            ),
            Some(model) => format!(
                "将使用 {} 基于最近 {} 条修改证据总结你的表达偏好草稿（可能产生少量费用），生成后需你确认才会生效。",
                model.title(),
                samples.pairs.len()
            ),
            None => format!(
                "将使用本机整理模型基于最近 {} 条修改证据总结你的表达偏好草稿（不联网、不产生费用），生成后需你确认才会生效。",
                samples.pairs.len()
            ),
        };
        let target_service = cloud_model.clone();
        let confirm_btn = if target_service.is_some() && !is_local_custom {
            "发送并生成"
        } else {
            "开始生成"
        };
        let samples_for_run = samples.clone();
        let svc_for_run = target_service.clone();
        body.child(confirm_modal_overlay(
            "生成表达偏好草稿",
            &notice,
            confirm_btn,
            false,
            move || {
                confirm.set(false);
                profile.generate(s, svc_for_run.clone(), samples_for_run.clone())
            },
            move || confirm.set(false),
        ))
    });
    view()
        .gap(px(4.))
        .child(active_panel)
        .child(draft_panel)
        .child(generate)
}

#[cfg(windows)]
pub(super) fn preview(s: Studio, mode: &str) {
    let records: Vec<Record> = (0..5)
        .map(|i| {
            let mut item = Record::new("语音输入", "已完成", format!("测试记录 {i}，明天开汇。"));
            item.pairs = vec![("汇".into(), "会".into()), ("侧试".into(), "测试".into())];
            item.learning = Learning::Active;
            item
        })
        .collect();
    let learned: Vec<LearnedRule> = records
        .iter()
        .map(|rec| LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: Some(rec.id),
            pairs: rec.pairs.clone(),
            active: true,
            candidate: false,
            ..Default::default()
        })
        .collect();
    s.history.items.set(records);
    s.history.learned.set(learned);
    if mode == "draft" {
        s.history
            .profile
            .draft
            .set("保留专业词汇，使用简体中文。".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_confirmed_local_edits_reach_the_summary_prompt() {
        let mut records: Vec<Record> = Vec::new();
        let mut learned: Vec<LearnedRule> = Vec::new();
        for _ in 0..5 {
            let mut r = Record::new("语音输入", "已完成", "不应发送完整原文".into());
            r.pairs = vec![
                ("甲".into(), "乙".into()),
                ("丙".into(), "丁".into()),
                ("示例".into(), "https://example.org".into()),
            ];
            r.learning = Learning::Active;
            learned.push(LearnedRule {
                id: uuid::Uuid::new_v4(),
                record_id: Some(r.id),
                pairs: r.pairs.clone(),
                active: true,
                candidate: false,
                ..Default::default()
            });
            records.push(r);
        }
        learned[0].active = false;
        assert!(Evidence::collect(&records, &learned).prompt().is_err());
        learned[0].active = true;
        let prompt = Evidence::collect(&records, &learned).prompt().unwrap();
        assert!(
            prompt.contains("甲")
                && !prompt.contains("完整原文")
                && !prompt.contains("example.org")
        );
        for _ in 0..20 {
            let rid = uuid::Uuid::new_v4();
            learned.push(LearnedRule {
                id: uuid::Uuid::new_v4(),
                record_id: Some(rid),
                pairs: vec![("甲".into(), "乙".into()), ("丙".into(), "丁".into())],
                active: true,
                candidate: false,
                ..Default::default()
            });
        }
        assert_eq!(Evidence::collect(&records, &learned).pairs.len(), 30)
    }

    #[test]
    fn disabled_learned_rules_do_not_resurrect_and_migrated_rules_do_not_double_count() {
        let mut rec = Record::new("语音输入", "已完成", "明天开会".into());
        rec.original = "明天开汇".into();
        rec.pairs = vec![("开汇".into(), "开会".into())];
        rec.learning = Learning::Active;

        // 已停用规则即使原记录仍是 Learning::Active + pairs，也不得复活进入证据
        let disabled_rule = LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("开汇".into(), "开会".into())],
            active: false,
            candidate: false,
            ..Default::default()
        };
        let ev_disabled = Evidence::collect(&[rec.clone()], &[disabled_rule]);
        assert_eq!(ev_disabled.samples, 0);
        assert_eq!(ev_disabled.entries, 0);

        // 从正式版迁移来的规则（record_id == None）与带 pairs 的记录共存时，只计数一次，不双重计数
        let migrated_rule = LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("开汇".into(), "开会".into())],
            active: true,
            candidate: false,
            ..Default::default()
        };
        let ev_migrated = Evidence::collect(&[rec], &[migrated_rule]);
        assert_eq!(ev_migrated.samples, 1);
        assert_eq!(ev_migrated.entries, 1);

        // 非词对的风格/标点改写样本（pairs 为空且 original != text）仍正常采集
        let mut style_rec = Record::new("语音输入", "已完成", "今天天气真好！".into());
        style_rec.original = "今天天气真好".into();
        style_rec.learning = Learning::Active;
        style_rec.correction_kind = "punctuation".into();
        let ev_style = Evidence::collect(&[style_rec], &[]);
        assert_eq!(ev_style.samples, 1);
        assert_eq!(ev_style.entries, 1);
        assert_eq!(ev_style.pairs[0].3, "punctuation");
    }
}
