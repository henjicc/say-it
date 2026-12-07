//! 屏幕感知句末灰字续写控制器：
//! - 仅在组合拼音为空、刚上屏前文 >= 3 字、停顿 300ms、非密码框、非代码编辑器且 GPU 模型已驻留时触发；
//! - 极短生成（20 tokens + 句末标点提前停止），复用屏幕上下文前缀状态快照；
//! - 无续写可见时 100% 放行 `Tab`；有续写可见时按 `Tab` 原生 Commit，任意其他键或 `Esc` 静默取消。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ime::screen_context::{format_llm_screen_prefix, CachedScreenContext};
use crate::ime::session::ImeSessionState;
use crate::state::ImeSettings;

/// 句末停顿防抖时长（位于 250~350ms 克制区间）。
pub(crate) const COMPLETION_DEBOUNCE: Duration = Duration::from_millis(300);
/// 极短生成 token 上限（位于 12~24 token 区间）。
pub(crate) const COMPLETION_MAX_TOKENS: usize = 20;
/// 续写推理硬超时预算。
pub(crate) const COMPLETION_TIMEOUT: Duration = Duration::from_millis(500);
/// 触发续写所需的最小已上屏前文字数。
pub(crate) const MIN_CONTEXT_CHARS: usize = 3;
/// 展示给用户的灰字续写最大字符数，避免视觉过长干扰打字。
const MAX_GHOST_CHARS: usize = 20;

fn completion_stop_sequences() -> Vec<String> {
    vec![
        "\n".to_string(),
        "。".to_string(),
        "！".to_string(),
        "？".to_string(),
        "；".to_string(),
        "<|im_end|>".to_string(),
    ]
}

fn ends_with_sentence_terminator(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .is_some_and(|ch| matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n'))
}

pub(crate) fn should_trigger_completion(
    settings: &ImeSettings,
    session: &ImeSessionState,
    recent_committed: &str,
    screen: Option<&CachedScreenContext>,
) -> bool {
    if !settings.enabled || !settings.ai_completion_enabled {
        return false;
    }
    if session.is_protected() || session.ascii_mode {
        return false;
    }
    // 严格要求组合拼音为空（刚上屏完半句话），绝不在打拼音中途弹出续写干扰选词。
    if session.composing || !session.preedit.is_empty() {
        return false;
    }
    // 代码编辑器/终端中默认不触发自然语言句末续写。
    if screen.is_some_and(|ctx| ctx.is_code_editor) {
        return false;
    }
    let trimmed = recent_committed.trim();
    if trimmed.chars().count() < MIN_CONTEXT_CHARS {
        return false;
    }
    if ends_with_sentence_terminator(trimmed) {
        return false;
    }
    true
}

/// 构造复用屏幕前缀快照的极短续写三段式提示词 `(prefix_key, head, body, tail)`。
/// 将已上屏前文预填到 `assistant` 续写开头，避免润色微调模型复述原文而不往下续写。
pub(crate) fn build_completion_prompt(
    screen: Option<&CachedScreenContext>,
    recent_committed: &str,
) -> (Option<String>, String, String, String) {
    let (prefix_key, head) = match screen {
        Some(ctx) if !ctx.summary.is_empty() => (
            Some(ctx.context_key.clone()),
            format_llm_screen_prefix(&ctx.summary),
        ),
        _ => (
            None,
            "<|im_start|>system\n你是中文输入法句末续写助手，参考上下文自然补全用户未说完的半句话。<|im_end|>\n<|im_start|>user\n"
                .to_string(),
        ),
    };
    let prev = recent_committed.trim().replace("<|", "< |");
    let body = "用户正在输入内容，请接着把当前这句话自然说完（简短续写，不超过15字）。".to_string();
    let tail = format!("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n{prev}");
    (prefix_key, head, body, tail)
}

/// 清洗模型返回的续写文本：剥离思考/意图标签、剔除与前文重叠的重复前缀并过滤无效短词。
pub(crate) fn sanitize_completion(raw: &str, recent_committed: &str) -> Option<String> {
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
    let text = text.trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '`' | ' ' | '\t'));
    if text.is_empty() {
        return None;
    }

    // 剥离模型可能照抄的前文尾段（例如前文“今天下午我们”，模型输出“今天下午我们开个会”）
    let prev = recent_committed.trim();
    let deduped = strip_overlapping_prefix(prev, text).trim();
    if deduped.is_empty() {
        return None;
    }

    // 过滤纯标点、过短（< 2 字）或明显重复前文结尾的片段
    let char_count = deduped.chars().count();
    if char_count < 2 {
        return None;
    }
    let has_meaningful = deduped
        .chars()
        .any(|c| c.is_alphanumeric() || matches!(c as u32, 0x4E00..=0x9FFF));
    if !has_meaningful {
        return None;
    }
    if prev.ends_with(deduped) {
        return None;
    }

    let clipped: String = deduped.chars().take(MAX_GHOST_CHARS).collect();
    Some(clipped)
}

fn strip_overlapping_prefix<'a>(prev: &str, completion: &'a str) -> &'a str {
    if let Some(rest) = completion.strip_prefix(prev) {
        return rest;
    }
    // 检查前文末尾 2..=12 个字符是否与续写开头重叠
    let prev_chars: Vec<char> = prev.chars().collect();
    let max_overlap = prev_chars.len().min(12);
    for len in (2..=max_overlap).rev() {
        let suffix: String = prev_chars[prev_chars.len() - len..].iter().collect();
        if let Some(rest) = completion.strip_prefix(&suffix) {
            return rest;
        }
    }
    completion
}

/// 按会话维护续写版本号与在途任务句柄：任意按键、失焦、切窗或进入密码框立即 `abort()` 取消在途任务。
#[derive(Default)]
pub(crate) struct ImeAiCompleter {
    generations: Mutex<HashMap<u64, u64>>,
    inflight: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
}

impl ImeAiCompleter {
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

    /// 上屏后启动 300ms 停顿续写任务；仅当 GPU 本地模型就绪且停顿期间无新输入时推送灰字建议。
    pub(crate) fn schedule<F>(
        self: &Arc<Self>,
        session_id: u64,
        key_revision: u64,
        recent_committed: String,
        screen: Option<CachedScreenContext>,
        on_ready: F,
    ) where
        F: FnOnce(u64, u64, String) + Send + 'static,
    {
        let gen = self.bump_generation(session_id);
        if !crate::providers::local_llm::is_ime_gpu_ready() {
            return;
        }
        let completer = Arc::clone(self);
        let handle = tauri::async_runtime::spawn(async move {
            tokio::time::sleep(COMPLETION_DEBOUNCE).await;
            if !completer.is_current(session_id, gen) {
                return;
            }
            if !crate::providers::local_llm::is_ime_gpu_ready() {
                return;
            }
            let started = std::time::Instant::now();
            let (prefix_key, head, body, tail) =
                build_completion_prompt(screen.as_ref(), &recent_committed);
            let raw = match crate::providers::local_llm::complete_ime_text(
                prefix_key,
                head,
                body,
                tail,
                COMPLETION_MAX_TOKENS,
                completion_stop_sequences(),
                COMPLETION_TIMEOUT,
            )
            .await
            {
                Ok(Some(raw)) => raw,
                Ok(None) => {
                    crate::application::diagnostics::event(
                        "debug",
                        "ime.ai.completionSkipped",
                        serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                    );
                    return;
                }
                Err(_) => {
                    crate::application::diagnostics::event(
                        "warn",
                        "ime.ai.completionFailed",
                        serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                    );
                    return;
                }
            };
            if !completer.is_current(session_id, gen) {
                return;
            }
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if let Some(ghost) = sanitize_completion(&raw, &recent_committed) {
                crate::application::diagnostics::event(
                    "info",
                    "ime.ai.completionReady",
                    serde_json::json!({
                        "ghostChars": ghost.chars().count(),
                        "elapsedMs": elapsed_ms,
                    }),
                );
                on_ready(session_id, key_revision, ghost);
            } else {
                crate::application::diagnostics::event(
                    "debug",
                    "ime.ai.completionFiltered",
                    serde_json::json!({
                        "rawChars": raw.chars().count(),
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

    #[test]
    fn completion_gate_blocks_password_composing_short_text_and_code_editor() {
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_completion_enabled = true;
        let mut sess = ImeSessionState::default();

        assert!(should_trigger_completion(&settings, &sess, "我们明天下午", None));
        assert!(!should_trigger_completion(&settings, &sess, "你好", None));
        assert!(!should_trigger_completion(&settings, &sess, "今天已完成。", None));

        // 组合拼音非空时不触发
        sess.composing = true;
        assert!(!should_trigger_completion(&settings, &sess, "我们明天下午", None));
        sess.composing = false;

        // 密码框绝不触发
        sess.is_password = true;
        assert!(!should_trigger_completion(&settings, &sess, "我们明天下午", None));
        sess.is_password = false;

        // 代码编辑器默认静默
        let code_ctx = CachedScreenContext {
            window_key: (1, 1),
            context_key: "k".into(),
            app_name: "Code".into(),
            window_title: None,
            summary: "fn main()".into(),
            is_code_editor: true,
            updated_at: std::time::Instant::now(),
        };
        assert!(!should_trigger_completion(
            &settings,
            &sess,
            "我们明天下午",
            Some(&code_ctx)
        ));
    }

    #[test]
    fn completion_prompt_prefills_recent_text_in_assistant_turn() {
        let (_, _, body, tail) = build_completion_prompt(None, "我们明天下午");
        assert!(!body.contains("我们明天下午"));
        assert!(tail.ends_with("</think>\n我们明天下午"));
    }

    #[test]
    fn sanitize_completion_strips_tags_overlap_and_rejects_duplicates() {
        assert_eq!(
            sanitize_completion("\n</think>\n<dictate>一起讨论方案", "我们明天下午"),
            Some("一起讨论方案".to_string())
        );
        assert_eq!(
            sanitize_completion("我们明天下午开个评审会", "我们明天下午"),
            Some("开个评审会".to_string())
        );
        assert_eq!(
            sanitize_completion("明天下午一起复盘", "我们明天下午"),
            Some("一起复盘".to_string())
        );
        assert_eq!(sanitize_completion("明天下午", "我们明天下午"), None);
        assert_eq!(sanitize_completion("。。。", "我们明天下午"), None);
        assert_eq!(sanitize_completion("好", "我们明天下午"), None);
    }
}
