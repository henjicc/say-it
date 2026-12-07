//! 本地 AI 候选语义打分重排调度器（L2 异步层）：
//! - 纯 CPU `librime` 永远 < 5ms 先出候选，本模块仅在后台防抖触发 `sayit-llm` `score`；
//! - 严格异步延迟预算（400ms 超时即丢弃，绝不阻塞按键）、击键版本号防过期、显著置信度阈值防候选跳动；
//! - 严禁冷加载大模型：仅在 GPU/Apple Silicon 模型已驻留且无语音抢占时运行。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ime::protocol::{CandidatePayload, CandidateSource, KeyResponseData};
use crate::ime::screen_context::{format_llm_screen_prefix, CachedScreenContext};
use crate::ime::session::ImeSessionState;
use crate::state::ImeSettings;

/// 参与 logprob 打分的最大候选数（Top-K）。
pub(crate) const MAX_RERANK_CANDIDATES: usize = 5;
/// 候选打分硬超时预算：后台异步执行不阻塞按键，超时直接丢弃回退纯 Rime。
pub(crate) const RERANK_TIMEOUT: Duration = Duration::from_millis(400);
/// 显著置信度阈值（平均 token logprob 差值）：防止势均力敌时候选反复跳动误选。
pub(crate) const MIN_SCORE_MARGIN: f32 = 0.65;
/// 触发自动重排的最小拼音字母数（约 2 音节以上）。
const MIN_PINYIN_LETTERS: usize = 4;
/// 视为长句歧义的拼音字母数阈值（达到后使用更短防抖）。
const LONG_SENTENCE_LETTERS: usize = 8;
const SHORT_DEBOUNCE: Duration = Duration::from_millis(90);
const NORMAL_DEBOUNCE: Duration = Duration::from_millis(140);

/// AI 重排应用后的结果包：包含刷新原生候选条所需的快照及与展示位一一对应的原始引擎索引。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RerankResult {
    pub(crate) response: KeyResponseData,
    /// 展示位 `i` 对应的底层引擎原始候选索引，供选中时直接调用 `engine.select_candidate(orig_idx)`，
    /// 保留长句剩余拼音并触发 Rime 用户词频学习。
    pub(crate) orig_indices: Vec<usize>,
}

fn pinyin_letter_count(preedit: &str) -> usize {
    preedit
        .bytes()
        .filter(|b| b.is_ascii_alphabetic())
        .count()
}

pub(crate) fn should_trigger_rerank(
    settings: &ImeSettings,
    session: &ImeSessionState,
    response: &KeyResponseData,
) -> bool {
    if !settings.enabled || !settings.ai_rerank_enabled {
        return false;
    }
    if session.is_protected() || session.ascii_mode {
        return false;
    }
    if !response.composing || response.page != 0 || response.candidates.len() < 2 {
        return false;
    }
    // 首位已命中屏幕热词时礼让屏幕专词，避免被通用语言模型压下去。
    if response.candidates[0].source == CandidateSource::ScreenHotword {
        return false;
    }
    pinyin_letter_count(&response.preedit) >= MIN_PINYIN_LETTERS
}

pub(crate) fn rerank_debounce_delay(preedit: &str) -> Duration {
    if pinyin_letter_count(preedit) >= LONG_SENTENCE_LETTERS {
        SHORT_DEBOUNCE
    } else {
        NORMAL_DEBOUNCE
    }
}

/// 构造复用屏幕上下文前缀快照的打分前缀，返回 `(prefix_key, screen_prefix, full_prefix)`。
/// `full_prefix` 前段与 `screen_prefix` 逐字节一致，使 `score` 仅缓存纯屏幕前缀而不覆写为带前文的整段 prompt。
pub(crate) fn build_rerank_prefix(
    screen: Option<&CachedScreenContext>,
    recent_committed: &str,
) -> (Option<String>, Option<String>, String) {
    let (prefix_key, screen_prefix, head) = match screen {
        Some(ctx) if !ctx.summary.is_empty() => {
            let sp = format_llm_screen_prefix(&ctx.summary);
            (Some(ctx.context_key.clone()), Some(sp.clone()), sp)
        }
        _ => (
            None,
            None,
            "<|im_start|>system\n你是中文输入法上下文语言模型，参考上下文精准预测用户输入。<|im_end|>\n<|im_start|>user\n"
                .to_string(),
        ),
    };
    let prev = recent_committed.trim().replace("<|", "< |");
    let full_prefix = if prev.is_empty() {
        format!(
            "{head}请续写用户正在输入的词语。<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n"
        )
    } else {
        format!(
            "{head}已输入前文：{prev}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n{prev}"
        )
    };
    (prefix_key, screen_prefix, full_prefix)
}

/// 根据 `score` 返回的 Top-K 平均 logprob 决定是否执行克制重排。
/// 仅当某非首位候选得分比原首位高出 `MIN_SCORE_MARGIN` 时，将其提升至首位并标 `AiReranked`。
pub(crate) fn apply_rerank_scores(
    base: &KeyResponseData,
    scores: &[f32],
) -> Option<RerankResult> {
    let k = base.candidates.len().min(MAX_RERANK_CANDIDATES);
    if k < 2 || scores.len() < k {
        return None;
    }
    let baseline = scores[0];
    if !baseline.is_finite() {
        return None;
    }

    let mut best_idx = 0usize;
    let mut best_score = baseline;
    for (idx, &score) in scores.iter().enumerate().take(k).skip(1) {
        if score.is_finite() && score > best_score {
            best_score = score;
            best_idx = idx;
        }
    }

    if best_idx == 0 || (best_score - baseline) < MIN_SCORE_MARGIN {
        return None;
    }

    let mut reordered: Vec<CandidatePayload> = Vec::with_capacity(base.candidates.len());
    let mut orig_indices: Vec<usize> = Vec::with_capacity(base.candidates.len());
    let mut promoted = base.candidates[best_idx].clone();
    promoted.source = CandidateSource::AiReranked;
    if promoted.comment.is_empty() {
        promoted.comment = "语义".to_string();
    }
    reordered.push(promoted);
    orig_indices.push(best_idx);

    for (idx, cand) in base.candidates.iter().enumerate() {
        if idx != best_idx {
            reordered.push(cand.clone());
            orig_indices.push(idx);
        }
    }
    for (idx, cand) in reordered.iter_mut().enumerate() {
        cand.label = (idx + 1).to_string();
    }

    let mut updated = base.clone();
    updated.candidates = reordered;
    updated.highlighted = 0;

    Some(RerankResult {
        response: updated,
        orig_indices,
    })
}

/// 每个会话的重排版本号与在途任务句柄管理：任意新击键、翻页、选词、失焦或进入密码框
/// 立即递增版本号并 `abort()` 在途异步任务，触发 `Withdraw::drop` 向 `sayit-llm` 发送 `cancel`。
#[derive(Default)]
pub(crate) struct ImeAiReranker {
    generations: Mutex<HashMap<u64, u64>>,
    inflight: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
}

impl ImeAiReranker {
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

    /// 异步调度一次候选重排，绝不阻塞按键 IPC 线程；结果通过回调安全回填。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn schedule<F>(
        self: &Arc<Self>,
        session_id: u64,
        key_revision: u64,
        base_response: KeyResponseData,
        screen: Option<CachedScreenContext>,
        recent_committed: String,
        on_ready: F,
    ) where
        F: FnOnce(u64, u64, RerankResult) + Send + 'static,
    {
        let gen = self.bump_generation(session_id);
        if !crate::providers::local_llm::is_ime_gpu_ready() {
            return;
        }
        let delay = rerank_debounce_delay(&base_response.preedit);
        let reranker = Arc::clone(self);

        let handle = tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            if !reranker.is_current(session_id, gen) {
                return;
            }
            if !crate::providers::local_llm::is_ime_gpu_ready() {
                return;
            }
            let candidates: Vec<String> = base_response
                .candidates
                .iter()
                .take(MAX_RERANK_CANDIDATES)
                .map(|c| c.text.clone())
                .collect();
            if candidates.len() < 2 {
                return;
            }
            let started = std::time::Instant::now();
            let (prefix_key, screen_prefix, prefix) =
                build_rerank_prefix(screen.as_ref(), &recent_committed);
            let scores = match crate::providers::local_llm::score_ime_candidates(
                prefix_key,
                screen_prefix,
                prefix,
                candidates,
                RERANK_TIMEOUT,
            )
            .await
            {
                Ok(Some(scores)) => scores,
                Ok(None) => {
                    crate::application::diagnostics::event(
                        "debug",
                        "ime.ai.rerankSkipped",
                        serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                    );
                    return;
                }
                Err(_) => {
                    crate::application::diagnostics::event(
                        "warn",
                        "ime.ai.rerankFailed",
                        serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                    );
                    return;
                }
            };
            if !reranker.is_current(session_id, gen) {
                return;
            }
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if let Some(result) = apply_rerank_scores(&base_response, &scores) {
                let promoted_from = result.orig_indices.first().copied().unwrap_or(0);
                crate::application::diagnostics::event(
                    "info",
                    "ime.ai.rerankApplied",
                    serde_json::json!({
                        "promotedFrom": promoted_from,
                        "candidateCount": scores.len(),
                        "elapsedMs": elapsed_ms,
                    }),
                );
                on_ready(session_id, key_revision, result);
            } else {
                crate::application::diagnostics::event(
                    "debug",
                    "ime.ai.rerankKeptBase",
                    serde_json::json!({
                        "candidateCount": scores.len(),
                        "elapsedMs": elapsed_ms,
                    }),
                );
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

    fn sample_response(preedit: &str, texts: &[&str], first_source: CandidateSource) -> KeyResponseData {
        KeyResponseData {
            eaten: true,
            commit: String::new(),
            preedit: preedit.into(),
            cursor: preedit.len() as i32,
            composing: true,
            status: ImeStatusPayload::default(),
            config: Default::default(),
            candidates: texts
                .iter()
                .enumerate()
                .map(|(i, t)| CandidatePayload {
                    text: (*t).into(),
                    comment: String::new(),
                    label: (i + 1).to_string(),
                    source: if i == 0 {
                        first_source
                    } else {
                        CandidateSource::Normal
                    },
                })
                .collect(),
            highlighted: 0,
            page: 0,
            is_last_page: true,
        }
    }

    #[test]
    fn rerank_promotes_candidate_only_when_score_margin_is_significant() {
        let base = sample_response("shengyin", &["生因", "声音", "省银"], CandidateSource::Normal);

        // 差值不足阈值（0.3 < 0.65）：克制不跳动。
        assert!(apply_rerank_scores(&base, &[-2.0, -1.7, -3.5]).is_none());

        // 差值超过阈值（1.2 >= 0.65）：将“声音”提升到首位并标记 AiReranked，重编序号。
        let reranked = apply_rerank_scores(&base, &[-2.8, -1.6, -3.5]).expect("应触发重排");
        assert_eq!(reranked.response.candidates[0].text, "声音");
        assert_eq!(reranked.response.candidates[0].source, CandidateSource::AiReranked);
        assert_eq!(reranked.response.candidates[0].label, "1");
        assert_eq!(reranked.response.candidates[1].text, "生因");
        assert_eq!(reranked.response.candidates[1].label, "2");
        assert_eq!(reranked.orig_indices, vec![1, 0, 2]);
    }

    #[test]
    fn trigger_gate_respects_password_field_settings_and_screen_hotword_priority() {
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_rerank_enabled = true;

        let mut sess = ImeSessionState::default();
        let normal = sample_response("ceshiyuju", &["测试语句", "侧室语句"], CandidateSource::Normal);
        assert!(should_trigger_rerank(&settings, &sess, &normal));
        assert_eq!(rerank_debounce_delay(&normal.preedit), SHORT_DEBOUNCE);

        // 密码框绝不触发重排
        sess.is_password = true;
        assert!(!should_trigger_rerank(&settings, &sess, &normal));
        sess.is_password = false;

        // 首位已是屏幕热词时不覆盖
        let hw_first = sample_response("shuoba", &["说吧", "说话"], CandidateSource::ScreenHotword);
        assert!(!should_trigger_rerank(&settings, &sess, &hw_first));

        // 拼音太短不触发
        let short = sample_response("ni", &["你", "拟"], CandidateSource::Normal);
        assert!(!should_trigger_rerank(&settings, &sess, &short));
    }

    #[test]
    fn rerank_prefix_aligns_with_warm_prefix_cache() {
        let ctx = CachedScreenContext {
            window_key: (1, 2),
            context_key: "deadbeef".into(),
            app_name: "Code".into(),
            window_title: None,
            summary: "讨论本地大模型推理".into(),
            is_code_editor: true,
            updated_at: std::time::Instant::now(),
        };
        let (key, screen_prefix, prefix) = build_rerank_prefix(Some(&ctx), "我们正在优化");
        assert_eq!(key.as_deref(), Some("deadbeef"));
        assert_eq!(screen_prefix.as_deref(), Some(format_llm_screen_prefix(&ctx.summary).as_str()));
        assert!(prefix.starts_with(&format_llm_screen_prefix(&ctx.summary)));
        assert!(prefix.ends_with("我们正在优化"));
    }

    #[tokio::test]
    async fn bump_generation_aborts_inflight_rerank_task_immediately() {
        let reranker = ImeAiReranker::default();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        struct DropSignal(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                if let Some(tx) = self.0.take() {
                    let _ = tx.send(());
                }
            }
        }
        let handle = tokio::spawn(async move {
            let _sig = DropSignal(Some(done_tx));
            let _ = started_tx.send(());
            std::future::pending::<()>().await;
        });
        reranker
            .inflight
            .lock()
            .unwrap()
            .insert(7, handle.abort_handle());
        started_rx.await.unwrap();
        reranker.bump_generation(7);
        tokio::time::timeout(Duration::from_secs(1), done_rx)
            .await
            .expect("bump_generation 应立即 abort 在途任务并触发资源释放")
            .unwrap();
    }
}
