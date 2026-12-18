use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use tokio_util::sync::CancellationToken;

use crate::application::customization;
use crate::application::smart_text;
use crate::state::RuntimeState;
use crate::text_align::{align_script, AlignWord, AlignedLine};

mod prompt;
use prompt::*;

static ACTIVE_CANCEL_SEQ: AtomicU64 = AtomicU64::new(0);
static ACTIVE_CANCEL: OnceLock<Mutex<Option<(u64, CancellationToken)>>> = OnceLock::new();

fn active_cancel_slot() -> &'static Mutex<Option<(u64, CancellationToken)>> {
    ACTIVE_CANCEL.get_or_init(|| Mutex::new(None))
}

/// 取消当前正在执行的字幕 AI 优化请求（含已发出的流式 HTTP 请求与尚未开始的后续分块）。
pub(crate) fn cancel_active_optimization() {
    if let Ok(mut guard) = active_cancel_slot().lock() {
        if let Some((_, token)) = guard.take() {
            token.cancel();
        }
    }
}

struct ActiveOptimizationGuard {
    seq: u64,
    token: CancellationToken,
}

impl ActiveOptimizationGuard {
    fn register() -> Self {
        let seq = ACTIVE_CANCEL_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let token = CancellationToken::new();
        if let Ok(mut guard) = active_cancel_slot().lock() {
            if let Some((_, previous)) = guard.replace((seq, token.clone())) {
                previous.cancel();
            }
        }
        Self { seq, token }
    }
}

impl Drop for ActiveOptimizationGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = active_cancel_slot().lock() {
            if guard.as_ref().is_some_and(|(seq, _)| *seq == self.seq) {
                *guard = None;
            }
        }
    }
}

pub(crate) async fn optimize_subtitles(
    state: &RuntimeState,
    words: &[AlignWord],
    annotated_text: &str,
    max_width: usize,
    strip_trailing_punctuation: bool,
    provider_id: Option<&str>,
    model: Option<&str>,
) -> Result<Vec<AlignedLine>, String> {
    if words.is_empty() {
        return Err("当前转写结果缺少逐字时间戳，无法执行字幕 AI 优化".into());
    }
    let chunks = split_transcript_chunks(annotated_text);
    if chunks.is_empty() {
        return Err("转写内容为空，无法优化字幕".into());
    }

    let guard = ActiveOptimizationGuard::register();
    let custom_prefs = customization::prefs(state);
    let local_spec = provider_id
        .map(|id| smart_text::local_task_spec(state, id))
        .transpose()?
        .flatten();
    if local_spec.is_none()
        && crate::application::translation::is_acp_llm_target(
            state,
            provider_id.unwrap_or("default"),
        )
    {
        return Err("字幕 AI 优化不支持 Agent（ACP），请在模型列表中改选云端或本地模型".into());
    }
    let local_hotwords: Vec<String> = custom_prefs
        .hotwords
        .iter()
        .map(|item| item.text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect();
    let system_prompt = build_system_prompt(max_width, strip_trailing_punctuation);
    let hotwords = customization::hotwords_as_text(&custom_prefs.hotwords);

    let mut all_lines = Vec::new();
    for chunk in &chunks {
        if guard.token.is_cancelled() {
            return Err("字幕 AI 优化已取消".into());
        }
        let raw_output = if let Some(spec) = &local_spec {
            tokio::select! {
                _ = guard.token.cancelled() => return Err("字幕 AI 优化已取消".into()),
                result = crate::providers::local_llm::subtitle_optimize(
                    spec,
                    chunk,
                    &local_hotwords,
                    max_width,
                    strip_trailing_punctuation,
                ) => result?,
            }
        } else {
            let user_prompt = build_user_prompt(chunk, &hotwords);
            // 走流式接口并显式关闭深度思考：既有更充裕的流式超时，又能在用户取消/切换文件时立即中止计费请求
            smart_text::stream_prompt(
                state,
                &system_prompt,
                &user_prompt,
                provider_id,
                model,
                Some("zero"),
                "subtitleOptimize",
                false,
                &[],
                guard.token.clone(),
                |_, _| {},
            )
            .await?
            .output
        };
        all_lines.extend(parse_subtitle_lines(&raw_output));
    }

    if guard.token.is_cancelled() {
        return Err("字幕 AI 优化已取消".into());
    }
    if all_lines.is_empty() {
        return Err("AI 未返回有效字幕内容，请重试或更换在线模型".into());
    }

    let aligned = align_script(words, &all_lines)?;
    Ok(aligned.lines)
}
