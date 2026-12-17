//! 触发式错拼音与同音专词整句纠错控制器：
//! - 严格仅在拼音组合态（`composing == true`）按下 `Ctrl+Enter` 主动触发，非组合态 100% 放行不劫持聊天发送键；
//! - 携带当前拼音串 + 水杉参考候选 + 脱敏屏幕上下文，以 `ImeCorrection` 优先级异步请求 `sayit-llm`；
//! - 立即推送 `AiHintState::CorrectionPending`（绝不阻塞按键 IPC），就绪后回填首位候选与 `CorrectionReady` 提示。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ime::protocol::{CandidatePayload, CandidateSource, KeyResponseData};
use crate::ime::screen_context::{format_llm_screen_prefix, CachedScreenContext};
use crate::ime::session::{CandidateOverrideTarget, ImeSessionState};
use crate::state::ImeSettings;

/// 主动整句纠错的硬超时预算（含首次从打分模式切回生成模式时的显卡图构建余量）。
pub(crate) const CORRECTION_TIMEOUT: Duration = Duration::from_millis(3_000);
const CORRECTION_MAX_TOKENS: usize = 64;

/// 纠错请求上下文快照（仅用于拼音组合态错拼与同音专词整句纠错）。
#[derive(Clone, Debug)]
pub(crate) struct CorrectionInput {
    pub(crate) preedit: String,
    pub(crate) engine_candidates: Vec<String>,
    pub(crate) recent_committed: String,
}

/// 严格限定仅在拼音组合态（`composing && !preedit.is_empty()`）触发，
/// 非组合态 100% 放行 `Ctrl+Enter` 避免劫持微信/飞书等应用的发送快捷键。
pub(crate) fn can_trigger_correction(
    settings: &ImeSettings,
    session: &ImeSessionState,
) -> bool {
    if !settings.enabled || !settings.ai_correction_enabled {
        return false;
    }
    if session.is_protected() || session.ascii_mode {
        return false;
    }
    session.composing && !session.preedit.trim().is_empty()
}

/// 构造错拼音/同音专词整句纠错提示词，复用屏幕上下文前缀状态快照。
pub(crate) fn build_correction_prompt(
    input: &CorrectionInput,
    screen: Option<&CachedScreenContext>,
) -> (Option<String>, String, String, String) {
    let (prefix_key, head) = match screen {
        Some(ctx) if !ctx.summary.is_empty() => (
            Some(ctx.context_key.clone()),
            format_llm_screen_prefix(&ctx.summary),
        ),
        _ => (
            None,
            "<|im_start|>system\n你是中文输入法错拼与同音字纠错助手，只输出纠正后的最终中文整句，不要解释。<|im_end|>\n<|im_start|>user\n"
                .to_string(),
        ),
    };

    let prev = input.recent_committed.trim().replace("<|", "< |");
    let raw_pinyin = input.preedit.trim().replace("<|", "< |");
    let refs = input
        .engine_candidates
        .iter()
        .take(3)
        .map(|c| c.replace("<|", "< |"))
        .collect::<Vec<_>>()
        .join(" / ");
    let mut body = String::from(
        "请结合屏幕内容修正下面输入法候选词中的同音字或错拼（只输出修正后的中文，不要扩写）：\n",
    );
    if !prev.is_empty() {
        body.push_str(&format!("上文：{prev}\n"));
    }
    if !refs.is_empty() {
        body.push_str(&format!("候选：{refs}\n"));
    }
    body.push_str(&format!("拼音：{raw_pinyin}\n"));

    let tail = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n".to_string();
    (prefix_key, head, body, tail)
}

/// 清洗纠错模型输出，去除思考块、意图标签、引号与多余换行。
pub(crate) fn sanitize_correction(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    if let Some(idx) = text.find("</think>") {
        text = text[idx + "</think>".len()..].trim();
    }
    for tag in ["<dictate>", "<edit>", "<translate>", "<ask>", "<define>"] {
        if let Some(stripped) = text.strip_prefix(tag) {
            text = stripped.trim();
        }
    }
    if let Some((first_line, _)) = text.split_once('\n') {
        text = first_line.trim();
    }
    let text = text.trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '`')).trim();
    if text.is_empty() || text.chars().count() > 80 {
        return None;
    }
    Some(text.to_string())
}

/// 将纠错结果置于当前拼音候选列表首位并标记 `AiReranked`（去重、重编序号）。
/// 首位合成整句标记为 `CommitSynthesized`，其余去重后保留精确 `EngineIndex(orig_idx)`。
pub(crate) fn inject_correction_candidate(
    base: &KeyResponseData,
    suggestion: &str,
) -> (KeyResponseData, Vec<CandidateOverrideTarget>) {
    let mut cands: Vec<CandidatePayload> = Vec::with_capacity(base.candidates.len() + 1);
    let mut targets: Vec<CandidateOverrideTarget> = Vec::with_capacity(base.candidates.len() + 1);
    cands.push(CandidatePayload {
        text: suggestion.to_string(),
        comment: "纠错".to_string(),
        label: "1".to_string(),
        source: CandidateSource::AiReranked,
    });
    targets.push(CandidateOverrideTarget::CommitSynthesized(
        suggestion.to_string(),
    ));
    for (orig_idx, cand) in base.candidates.iter().enumerate() {
        if cand.text != suggestion {
            cands.push(cand.clone());
            targets.push(CandidateOverrideTarget::EngineIndex(orig_idx));
        }
    }
    for (idx, cand) in cands.iter_mut().enumerate() {
        cand.label = (idx + 1).to_string();
    }
    let mut next = base.clone();
    next.candidates = cands;
    next.highlighted = 0;
    (next, targets)
}

#[derive(Default)]
pub(crate) struct ImeAiCorrector {
    generations: Mutex<HashMap<u64, u64>>,
    inflight: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
}

impl ImeAiCorrector {
    fn abort_inflight(&self, session_id: u64) {
        if let Ok(mut map) = self.inflight.lock() {
            if let Some(handle) = map.remove(&session_id) {
                handle.abort();
            }
        }
    }

    pub(crate) fn bump_generation(&self, session_id: u64) -> u64 {
        self.abort_inflight(session_id);
        let Ok(mut map) = self.generations.lock() else {
            return 0;
        };
        let next = map.get(&session_id).copied().unwrap_or(0).wrapping_add(1);
        map.insert(session_id, next);
        next
    }

    pub(crate) fn is_current(&self, session_id: u64, gen: u64) -> bool {
        self.generations
            .lock()
            .ok()
            .and_then(|map| map.get(&session_id).copied())
            == Some(gen)
    }

    pub(crate) fn clear_session(&self, session_id: u64) {
        self.abort_inflight(session_id);
        if let Ok(mut map) = self.generations.lock() {
            map.remove(&session_id);
        }
    }

    /// 异步执行整句纠错；完成或失败时通过 `on_finished` 回调（`Some(suggestion)` 表示就绪，`None` 表示清除加载态）。
    pub(crate) fn trigger<F>(
        self: &Arc<Self>,
        session_id: u64,
        key_revision: u64,
        input: CorrectionInput,
        screen: Option<CachedScreenContext>,
        on_finished: F,
    ) where
        F: FnOnce(u64, u64, Option<String>) + Send + 'static,
    {
        let gen = self.bump_generation(session_id);
        let corrector = Arc::clone(self);
        let handle = tauri::async_runtime::spawn(async move {
            if !crate::providers::local_llm::is_ime_model_ready() {
                if corrector.is_current(session_id, gen) {
                    on_finished(session_id, key_revision, None);
                }
                return;
            }
            let started = std::time::Instant::now();
            let (prefix_key, head, body, tail) = build_correction_prompt(&input, screen.as_ref());
            let suggestion = match crate::providers::local_llm::correct_ime_sentence(
                prefix_key,
                head,
                body,
                tail,
                CORRECTION_MAX_TOKENS,
                CORRECTION_TIMEOUT,
            )
            .await
            {
                Ok(Some(raw)) => sanitize_correction(&raw).filter(|s| {
                    // 拒绝模型把原始拼音原样回显当作“纠错结果”。
                    !s.eq_ignore_ascii_case(input.preedit.trim())
                }),
                _ => None,
            };
            crate::application::diagnostics::event(
                "info",
                "ime.ai.correctionFinished",
                serde_json::json!({
                    "hasSuggestion": suggestion.is_some(),
                    "elapsedMs": started.elapsed().as_millis() as u64,
                }),
            );
            if corrector.is_current(session_id, gen) {
                on_finished(session_id, key_revision, suggestion);
            }
        });
        if let Ok(mut map) = self.inflight.lock() {
            if self.is_current(session_id, gen) {
                map.insert(session_id, handle.inner().abort_handle());
            } else {
                handle.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ime::protocol::ImeStatusPayload;

    #[test]
    fn correction_gate_requires_composing_and_blocks_password_and_ascii_mode() {
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_correction_enabled = true;
        let mut sess = ImeSessionState {
            composing: true,
            preedit: "woxiangzhao".into(),
            ..Default::default()
        };
        assert!(can_trigger_correction(&settings, &sess));

        sess.is_password = true;
        assert!(!can_trigger_correction(&settings, &sess));
        sess.is_password = false;

        sess.ascii_mode = true;
        assert!(!can_trigger_correction(&settings, &sess));
        sess.ascii_mode = false;

        // 非组合态严格禁止触发，避免劫持聊天应用 Ctrl+Enter 发送键。
        sess.composing = false;
        sess.preedit.clear();
        assert!(!can_trigger_correction(&settings, &sess));
    }

    #[test]
    fn inject_correction_candidate_places_suggestion_first_and_preserves_engine_indices() {
        let base = KeyResponseData {
            eaten: true,
            preedit: "woxiangzhao".into(),
            composing: true,
            status: ImeStatusPayload::default(),
            candidates: vec![
                CandidatePayload {
                    text: "我香找".into(),
                    comment: String::new(),
                    label: "1".into(),
                    source: CandidateSource::Normal,
                },
                CandidatePayload {
                    text: "我想找".into(),
                    comment: String::new(),
                    label: "2".into(),
                    source: CandidateSource::Normal,
                },
                CandidatePayload {
                    text: "我乡找".into(),
                    comment: String::new(),
                    label: "3".into(),
                    source: CandidateSource::Normal,
                },
            ],
            ..Default::default()
        };
        let (updated, targets) = inject_correction_candidate(&base, "我想找");
        assert_eq!(updated.candidates.len(), 3);
        assert_eq!(updated.candidates[0].text, "我想找");
        assert_eq!(updated.candidates[0].source, CandidateSource::AiReranked);
        assert_eq!(updated.candidates[0].comment, "纠错");
        assert_eq!(updated.candidates[0].label, "1");
        assert_eq!(updated.candidates[1].text, "我香找");
        assert_eq!(updated.candidates[1].label, "2");
        assert_eq!(
            targets,
            vec![
                CandidateOverrideTarget::CommitSynthesized("我想找".into()),
                CandidateOverrideTarget::EngineIndex(0),
                CandidateOverrideTarget::EngineIndex(2),
            ]
        );
    }

    #[test]
    fn sanitize_correction_strips_think_and_quotes() {
        assert_eq!(
            sanitize_correction("\n</think>\n\"我想找个会议室\"\n补充说明"),
            Some("我想找个会议室".to_string())
        );
        assert_eq!(sanitize_correction("   "), None);
    }
}
