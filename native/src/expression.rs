use super::*;
use crate::{application::Service, correction::has_sensitive_content, engine, services};
use serde_json::{Value, json};

include!("../../src-tauri/src/application/learning/summary.rs");

#[derive(Clone, PartialEq, Default)]
pub(super) struct Evidence {
    pairs: Vec<(String, String)>,
    pub(super) entries: usize,
    pub(super) samples: usize,
}
impl Evidence {
    #[cfg(test)]
    pub(super) fn collect(records: &[Record]) -> Self {
        Self::collect_from(records, &[], 3650)
    }
    pub(super) fn collect_from(
        records: &[Record],
        learned: &[LearnedRule],
        retention_days: u32,
    ) -> Self {
        let cutoff = super::cutoff_ts(retention_days);
        let mut result = Self::default();
        let mut seen_records = std::collections::HashSet::new();
        for rule in learned
            .iter()
            .filter(|r| r.active && (r.created_at <= 0 || r.created_at >= cutoff))
        {
            if let Some(rid) = rule.record_id {
                seen_records.insert(rid);
            }
            let start = result.samples;
            for pair in &rule.pairs {
                if has_sensitive_content(&pair.0) || has_sensitive_content(&pair.1) {
                    continue;
                }
                result.samples += 1;
                if result.pairs.len() < MAX_SUMMARY_SAMPLES {
                    result.pairs.push(pair.clone())
                }
            }
            result.entries += usize::from(result.samples > start);
        }
        for item in records.iter().filter(|e| {
            !seen_records.contains(&e.id)
                && e.learning == Learning::Active
                && e.kind == Page::Dictation.name()
                && e.status == "已完成"
                && (e.created_at <= 0 || e.created_at >= cutoff)
        }) {
            let start = result.samples;
            for pair in &item.pairs {
                if has_sensitive_content(&pair.0) || has_sensitive_content(&pair.1) {
                    continue;
                }
                result.samples += 1;
                if result.pairs.len() < MAX_SUMMARY_SAMPLES {
                    result.pairs.push(pair.clone())
                }
            }
            result.entries += usize::from(result.samples > start);
        }
        result
    }
    fn enough(&self) -> bool {
        self.entries >= SUMMARY_MIN_ENTRIES as usize && self.samples >= SUMMARY_MIN_SAMPLES as usize
    }
    fn prompt(&self) -> Result<String, String> {
        if !self.enough() {
            return Err("已确认的修改样本不足".into());
        }
        let samples=self.pairs.iter().map(|(before,after)|json!({"before":before,"after":after,"application":"","kind":"lexical"})).collect::<Vec<_>>();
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
    ) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let profile = Self {
            sender: stored(tx),
            running: signal(false),
            draft: signal(String::new()),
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
                    Ok(summary) => profile.draft.set(summary),
                    Err(e) => message.set(e),
                }
            }
        });
        profile
    }
    fn generate(self, s: Studio, service: Service, evidence: Evidence) {
        if s.preview || self.running.get_untracked() {
            return;
        }
        let days = s
            .prefs
            .with_untracked(|p| p.history_prefs.learning_retention_days);
        if !s
            .prefs
            .with_untracked(|p| p.history && p.default_service() == Some(&service))
            || s.history.evidence_untracked(days) != evidence
        {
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
                    let never = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
                    let output = engine::local_runtime()?.block_on(
                        services::complete_for_dictation(
                            &service,
                            dir,
                            SUMMARY_INSTRUCTION,
                            &prompt,
                            &prefs,
                            &never,
                        ),
                    )?;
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

fn save_expression(s: Studio, value: String) -> bool {
    if !s.can_save || s.preview {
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
    let clearing = signal(false);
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
            .when(clearing.get(), |v| {
                v.child(button("取消", false, move || clearing.set(false)))
            })
            .child(button(
                if clearing.get() {
                    "确认移除"
                } else {
                    "移除"
                },
                false,
                move || {
                    if clearing.get_untracked() {
                        if save_expression(s, String::new()) {
                            clearing.set(false)
                        }
                    } else {
                        clearing.set(true)
                    }
                },
            ))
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
            .child(button("放弃", false, move || {
                profile.draft.set(String::new())
            }))
            .child(
                button("确认生效", true, move || {
                    if save_expression(s, draft.clone()) {
                        profile.draft.set(String::new());
                        clearing.set(false);
                    }
                })
                .tooltip(line(
                    "单独保存为本机听写润色偏好，清空历史后仍会保留。",
                    12.,
                    t.fg,
                )),
            )
    });
    let generate = dynamic(move || {
        let enough = evidence.with(Evidence::enough);
        let running = profile.running.get();
        let local = s
            .prefs
            .with(|p| p.execution == crate::application::ExecutionMode::Local);
        let enabled = !local && s.prefs.with(|p| p.history) && (s.can_save || s.preview);
        let model = s.prefs.with(|p| p.default_service().cloned());
        let preparing = confirm.get();
        let request = secondary(
            if running {
                "正在生成…"
            } else {
                "生成表达偏好"
            },
            move || {
                if s.prefs.with_untracked(|p| p.default_service().is_none()) {
                    if s.try_go(Page::Models) {
                        s.tab.set(0)
                    }
                    s.message.set("请先在用途页选择默认大模型。".into());
                } else {
                    reveal();
                    confirm.set(true)
                }
            },
        )
        .disabled(
            !enough || !enabled || running || preparing || !profile.draft.with(String::is_empty),
        );
        let body = view()
            .child(row("表达偏好", request))
            .when(!enough || !enabled, |v| {
                v.child(line(
                    if local {
                        "纯本地模式下已暂停生成表达偏好"
                    } else if !s.can_save && !s.preview {
                        "本机偏好不可写"
                    } else if !enabled {
                        "请先开启本次运行保留历史"
                    } else {
                        "需要至少 10 条有效证据，来自 5 次不同语音输入"
                    },
                    12.,
                    t.subtle,
                ))
            });
        let Some(model) = model.filter(|_| preparing && enabled && enough) else {
            return body;
        };
        let samples = evidence.get();
        let notice = format!(
            "将向 {} 发送以下 {} 条局部修改，可能产生费用。请确认没有私人内容。",
            model.title(),
            samples.pairs.len()
        );
        let actions = view()
            .flex_row()
            .justify_end()
            .gap(px(6.))
            .child(button("取消", false, move || confirm.set(false)))
            .child(button("发送并生成", true, {
                let samples = samples.clone();
                move || {
                    confirm.set(false);
                    profile.generate(s, model.clone(), samples.clone())
                }
            }));
        body.child(
            view()
                .gap(px(8.))
                .py(px(10.))
                .child(line("生成表达偏好草稿", 13., t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(line(notice, 13., t.fg))
                .child(line(pair_text(&samples.pairs), 12., t.subtle))
                .child(actions),
        )
    });
    view()
        .gap(px(4.))
        .child(active_panel)
        .child(draft_panel)
        .child(generate)
}

#[cfg(windows)]
pub(super) fn preview(s: Studio, mode: &str) {
    let records = (0..5)
        .map(|i| {
            let mut item = Record::new("语音输入", "已完成", format!("测试记录 {i}，明天开汇。"));
            item.pairs = vec![("汇".into(), "会".into()), ("侧试".into(), "测试".into())];
            item.learning = Learning::Active;
            item
        })
        .collect();
    s.history.items.set(records);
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
        let mut item = Record::new("语音输入", "已完成", "不应发送完整原文".into());
        item.pairs = vec![
            ("甲".into(), "乙".into()),
            ("丙".into(), "丁".into()),
            ("示例".into(), "https://example.org".into()),
        ];
        item.learning = Learning::Active;
        let mut records = vec![item; 5];
        records[0].learning = Learning::Pending;
        assert!(Evidence::collect(&records).prompt().is_err());
        records[0].learning = Learning::Active;
        let prompt = Evidence::collect(&records).prompt().unwrap();
        assert!(
            prompt.contains("甲")
                && !prompt.contains("完整原文")
                && !prompt.contains("example.org")
        );
        records.extend(vec![records[0].clone(); 20]);
        assert_eq!(Evidence::collect(&records).pairs.len(), 30)
    }
}
