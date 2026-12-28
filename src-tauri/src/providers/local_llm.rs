//! 本地听写整理模型。推理在独立进程 `sayit-llm` 里跑（见 `src-tauri/llm-engine`），这里管它的
//! 启动、加载、请求和回收。整理规则已经训进模型权重，输入只有场景、词表和原文，
//! 格式必须与训练时逐字一致。

mod prompt;
pub(crate) use prompt::*;
pub use prompt::{Intent, IntentInput, PolishInput, Polished};
use super::plugin::LocalModelSpec;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

pub const ENGINE: &str = "llama-cpp";
/// 用过之后模型留在内存里的时间。连续听写不用反复加载，闲下来就退出进程、让出显存。
const LINGER: Duration = Duration::from_secs(10 * 60);

/// 显卡上一两秒内就有结果，处理器上整理长文可能要几十秒；等这么久说明推理进程卡住了。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const PROMPT_TAIL: &str = "</text><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
/// v12 自适应思考协议：让模型自主决定输出空思考（`\n</think>\n<tag>...`）或一句简短推理（`原因\n</think>\n<tag>...`）。
const V12_ADAPTIVE_TAIL: &str = "</text><|im_end|>\n<|im_start|>assistant\n<think>\n";
/// 提示词加输出的 token 上限，够整理两三千字的一段话。
const CONTEXT_TOKENS: u64 = 8192;
/// 专属轻量输入法模型（0.6B）的上下文上限：覆写屏幕摘要 + 候选重排/纠错，显存更省。
// 输入法推理入口目前仅由 Windows IME 驱动；接入 macOS 输入法后移除下方非 Windows 的 dead_code 标记。
#[cfg_attr(not(windows), allow(dead_code))]
const IME_CONTEXT_TOKENS: u64 = 2048;
/// 一次前向最多验证的草稿 token 数（照抄上一版结果连续全中时才用满，平常 7 个）。每多一个，
/// 要多留一份循环状态快照（4B 约 50 MB）。Apple 芯片上批量 16 每个 token 比批量 8 便宜约四分之一；
/// Vulkan 上超过 8 个单次前向明显变贵。实测见 `docs/experience/本地听写整理模型的选型提速与显存实测.md`。
#[cfg(target_os = "macos")]
const DRAFT_TOKENS: u64 = 15;
#[cfg(not(target_os = "macos"))]
const DRAFT_TOKENS: u64 = 7;

static ENGINE_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn configure_engine_path(path: PathBuf) {
    let _ = ENGINE_PATH.set(path);
}

/// 安装后推理程序在主程序旁边（Tauri 打包 sidecar 时去掉目标三元组）；开发时用
/// `npm run llm-engine:build` 放进 `src-tauri/binaries/` 的带三元组副本。
#[cfg(any(windows, target_os = "macos"))]
pub fn bundled_engine_path() -> PathBuf {
    #[cfg(windows)]
    const TRIPLE: &str = "x86_64-pc-windows-msvc";
    #[cfg(target_os = "macos")]
    const TRIPLE: &str = "aarch64-apple-darwin";
    let suffix = std::env::consts::EXE_SUFFIX;
    #[cfg(debug_assertions)]
    {
        let binaries_dir = if cfg!(sayit_sdk_host) {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("binaries")
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries")
        };
        let sidecar = binaries_dir.join(format!("sayit-llm-{TRIPLE}{suffix}"));
        if sidecar.is_file() {
            return sidecar;
        }
        return std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join(format!("sayit-llm{suffix}"))))
            .filter(|path| path.is_file())
            .unwrap_or(sidecar);
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = TRIPLE;
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join(format!("sayit-llm{suffix}"))))
            .unwrap_or_else(|| PathBuf::from(format!("sayit-llm{suffix}")))
    }
}
fn strip_think_block(output: &str) -> &str {
    match output.find("</think>") {
        Some(end) => output[end + "</think>".len()..].trim_start(),
        None => output.trim_start(),
    }
}

fn parse_output(output: &str, intent: Option<&IntentInput>, adaptive_think: bool) -> Polished {
    if let Some(forced) = intent.and_then(|intent| intent.forced) {
        return Polished { intent: forced, text: output.trim().to_string() };
    }
    let body = if adaptive_think {
        strip_think_block(output)
    } else {
        output.trim()
    };
    if intent.is_some() {
        for (intent, tag) in INTENT_TAGS {
            if let Some(text) = body.strip_prefix(tag) {
                return Polished { intent, text: text.trim().to_string() };
            }
        }
    }
    Polished { intent: Intent::Dictate, text: body.trim().to_string() }
}

/// 模型包在 `modelPack.params.intentTags` 里声明输出带意图标签；1.0.2 及以前的包没有，照旧只做听写。
pub fn supports_intent(spec: &LocalModelSpec) -> bool {
    spec.params.get("intentTags").and_then(Value::as_bool) == Some(true)
}

/// 模型包在 `modelPack.params.adaptiveThink` 里声明使用 v12 自适应思考与单换行收尾协议。
pub fn supports_adaptive_think(spec: &LocalModelSpec) -> bool {
    spec.params.get("adaptiveThink").and_then(Value::as_bool) == Some(true)
}

/// 模型包在 `modelPack.params.multiTask` 里声明支持字幕翻译、字幕优化与纪要总结等显式 `<task>` 模式。
pub fn supports_tasks(spec: &LocalModelSpec) -> bool {
    spec.params.get("multiTask").and_then(Value::as_bool) == Some(true)
}

fn polish_tail(intent: Option<&IntentInput>, adaptive_think: bool) -> String {
    let forced = intent.and_then(|intent| intent.forced);
    if !adaptive_think {
        return format!("{PROMPT_TAIL}{}", forced.map_or("", Intent::tag));
    }
    match (intent, forced) {
        (_, Some(forced)) => format!("{V12_FORCED_TAIL}{}", forced.tag()),
        (Some(_), None) => V12_ADAPTIVE_TAIL.to_string(),
        (None, None) => V12_FORCED_TAIL.to_string(),
    }
}

/// 选中文字只取开头这么多字符，与训练样本一致；超出时以 … 结尾。
pub const SELECTION_CHARS: usize = 2000;

/// 屏幕文字上限（对齐窗口 OCR 的 2000 字预算）；超出时保留头部元信息与正文末尾最新内容。
const SCREEN_CHARS: usize = 2000;
/// 长听写分块时保留原始屏幕文字的字符预算，为前文已润色尾段与分隔标题留出空间。
const CHUNK_BASE_SCREEN_CHARS: usize = 1600;
/// 长听写滚动上下文里传入的「前文已润色尾段」上限字符数。
const CHUNK_PREV_TAIL_CHARS: usize = 280;
/// 1.7B / 4B 本地模型超过该长度时自动分块润色，避免长文 OOD 吞句；9B 放宽到 1000 字保留全局编号。
const LONG_DICTATION_THRESHOLD_SMALL: usize = 420;
const LONG_DICTATION_THRESHOLD_9B: usize = 1000;
const CHUNK_TARGET_CHARS: usize = 280;
const CHUNK_MIN_CHARS: usize = 160;
const CHUNK_TOPIC_MIN_CHARS: usize = 180;
const CHUNK_HARD_MAX_CHARS: usize = 380;
const CHUNK_TAIL_MERGE_CHARS: usize = 90;
const CHUNK_TAIL_MERGE_LIMIT: usize = 440;

const TOPIC_START_CUES: &[&str] = &[
    "首先",
    "第一",
    "第二",
    "第三",
    "第四",
    "第五",
    "另外",
    "还有",
    "其次",
    "再者",
    "最后",
    "总结一下",
    "总之",
];

fn long_dictation_threshold(spec: &LocalModelSpec) -> usize {
    if let Some(custom) = spec.params.get("longChunkThreshold").and_then(Value::as_u64) {
        return custom as usize;
    }
    let id_lower = spec.plugin_id.to_lowercase();
    let model_lower = spec
        .params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    if id_lower.contains("9b") || model_lower.contains("9b") {
        LONG_DICTATION_THRESHOLD_9B
    } else {
        LONG_DICTATION_THRESHOLD_SMALL
    }
}

fn should_chunk_dictation(spec: &LocalModelSpec, input: &PolishInput) -> bool {
    let threshold = long_dictation_threshold(spec);
    if threshold == 0 || input.text.chars().count() <= threshold {
        return false;
    }
    match &input.intent {
        None => true,
        Some(intent) => {
            intent.editable
                && intent.selection.is_empty()
                && matches!(intent.forced, None | Some(Intent::Dictate))
        }
    }
}

fn split_sentences_for_chunking(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        buf.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n') {
            if !buf.trim().is_empty() {
                sentences.push(std::mem::take(&mut buf));
            } else {
                buf.clear();
            }
        }
    }
    if !buf.trim().is_empty() {
        sentences.push(buf);
    }

    // 单句超长（例如无标点长口述）时按弱标点或硬上限拆开。
    let mut out = Vec::with_capacity(sentences.len());
    for sent in sentences {
        if sent.chars().count() <= CHUNK_HARD_MAX_CHARS {
            out.push(sent);
            continue;
        }
        let mut soft = String::new();
        let mut soft_chars = 0usize;
        for ch in sent.chars() {
            soft.push(ch);
            soft_chars += 1;
            let at_weak = matches!(ch, '，' | ',' | '；' | ';');
            if (at_weak && soft_chars >= CHUNK_MIN_CHARS) || soft_chars >= CHUNK_HARD_MAX_CHARS {
                out.push(std::mem::take(&mut soft));
                soft_chars = 0;
            }
        }
        if !soft.trim().is_empty() {
            out.push(soft);
        }
    }
    out
}

/// 按强句界与话题转折词把超长口述切分为每块 200~360 字的自然语义段，避免孤儿短尾。
fn chunk_dictation_text(text: &str) -> Vec<String> {
    let sentences = split_sentences_for_chunking(text.trim());
    if sentences.is_empty() {
        return Vec::new();
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for sent in sentences {
        let sent_trimmed = sent.trim();
        let sent_chars = sent.chars().count();
        let starts_topic = TOPIC_START_CUES.iter().any(|cue| sent_trimmed.starts_with(cue));
        let should_flush = current_chars > 0
            && ((current_chars >= CHUNK_MIN_CHARS && current_chars + sent_chars > CHUNK_TARGET_CHARS)
                || (current_chars >= CHUNK_TOPIC_MIN_CHARS && starts_topic)
                || current_chars + sent_chars > CHUNK_HARD_MAX_CHARS);
        if should_flush {
            let flushed = current.trim().to_string();
            if !flushed.is_empty() {
                chunks.push(flushed);
            }
            current.clear();
            current_chars = 0;
        }
        current.push_str(&sent);
        current_chars += sent_chars;
    }

    let tail = current.trim().to_string();
    if !tail.is_empty() {
        let tail_chars = tail.chars().count();
        if let Some(last) = chunks.last_mut() {
            if tail_chars < CHUNK_TAIL_MERGE_CHARS
                && last.chars().count() + tail_chars <= CHUNK_TAIL_MERGE_LIMIT
            {
                last.push_str(&tail);
                return chunks;
            }
        }
        chunks.push(tail);
    }
    chunks
}

fn parse_numbered_prefix(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let digit_end = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digit_end == 0 {
        return None;
    }
    let rest = &trimmed[digit_end..];
    let body = rest.strip_prefix(". ")?;
    let num = trimmed[..digit_end].parse::<usize>().ok()?;
    Some((num, body))
}

fn last_numbered_item(text: &str) -> Option<usize> {
    let mut last_num = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((num, _)) = parse_numbered_prefix(trimmed) {
            last_num = Some(num);
        } else {
            last_num = None;
        }
    }
    last_num
}

fn ensure_non_final_chunk_punctuation(chunk: &str) -> String {
    let trimmed = chunk.trim_end();
    let Some(last) = trimmed.chars().last() else {
        return String::new();
    };
    if matches!(
        last,
        '。' | '！' | '？' | '!' | '?' | '：' | ':' | '…' | '；' | ';' | '.'
    ) {
        return trimmed.to_string();
    }
    let has_cjk = trimmed.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    format!("{trimmed}{}", if has_cjk { '。' } else { '.' })
}

fn fix_orphan_leading_numbering(chunk: &str, prev_last_num: Option<usize>) -> String {
    let lines: Vec<&str> = chunk.lines().collect();
    let Some(first_idx) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return String::new();
    };
    let Some((first_num, _)) = parse_numbered_prefix(lines[first_idx]) else {
        return chunk.to_string();
    };
    if first_num <= 1 || prev_last_num == Some(first_num - 1) {
        return chunk.to_string();
    }
    // 找出块首连续的有序列表项区间（允许与后续非列表正文分开）。
    let mut seq_indices = Vec::new();
    let mut expected = first_num;
    for (idx, line) in lines.iter().enumerate().skip(first_idx) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((num, _)) = parse_numbered_prefix(trimmed) {
            if num == expected {
                seq_indices.push(idx);
                expected += 1;
                continue;
            }
        }
        break;
    }
    if seq_indices.is_empty() {
        return chunk.to_string();
    }
    let mut rebuilt: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
    if seq_indices.len() == 1 {
        let idx = seq_indices[0];
        if let Some((_, body)) = parse_numbered_prefix(lines[idx]) {
            rebuilt[idx] = body.to_string();
        }
    } else {
        for (offset, idx) in seq_indices.into_iter().enumerate() {
            if let Some((_, body)) = parse_numbered_prefix(lines[idx]) {
                rebuilt[idx] = format!("{}. {body}", offset + 1);
            }
        }
    }
    rebuilt.join("\n")
}

/// 拼接长听写分块输出：
/// 1. `assistant` 场景下模型会省略单次输出末尾句号，拼接非末块时补全终结标点，避免中间段落缺句号；
/// 2. 切块若把“第二”等词劈到后块开头且前块没有对应有序列表，清理孤立编号或从 `1.` 重排。
fn join_polished_chunks(outputs: &[String]) -> String {
    let non_empty: Vec<&str> = outputs
        .iter()
        .map(|raw| raw.trim())
        .filter(|trimmed| !trimmed.is_empty())
        .collect();
    let total = non_empty.len();
    let mut result: Vec<String> = Vec::with_capacity(total);
    let mut prev_last_num: Option<usize> = None;

    for (idx, trimmed) in non_empty.into_iter().enumerate() {
        let fixed_num = fix_orphan_leading_numbering(trimmed, prev_last_num);
        let is_last = idx + 1 == total;
        let final_chunk = if is_last {
            fixed_num
        } else {
            ensure_non_final_chunk_punctuation(&fixed_num)
        };
        prev_last_num = last_numbered_item(&final_chunk);
        result.push(final_chunk);
    }

    result.join("\n\n")
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    text.chars().skip(total - max_chars).collect()
}

/// 窗口正文的起始行标记（顺序与 `active_app_context::model::format_with_dynamic` 一致）。
const SCREEN_BODY_MARKERS: [&str; 3] = ["当前可见文字：", "当前文档文字：", "窗口可见文字："];

fn find_screen_body_start(text: &str) -> Option<(usize, &'static str)> {
    let mut offset = 0;
    for line in text.split('\n') {
        for marker in SCREEN_BODY_MARKERS {
            if line.starts_with(marker) {
                return Some((offset, marker));
            }
        }
        offset += line.len() + 1;
    }
    None
}

/// 屏幕上下文超长时保留开头的固定元信息与动态操作（应用、窗口、选区、输入区、说话时的操作），
/// 对后面的大段窗口正文优先保留末尾（屏幕靠下方、最新的内容）。
fn truncate_screen(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    if let Some((body_start, marker)) = find_screen_body_start(trimmed) {
        let prefix_len = body_start + marker.len();
        let prefix = &trimmed[..prefix_len];
        let prefix_chars = prefix.chars().count();
        if prefix_chars < max_chars {
            let tail = tail_chars(&trimmed[prefix_len..], max_chars - prefix_chars);
            return format!("{prefix}{tail}");
        }
        // 元信息本身已占满预算时退回头部截取，保住应用、窗口与动态操作。
        return trimmed.chars().take(max_chars).collect();
    }
    tail_chars(trimmed, max_chars)
}

/// 把原始屏幕上下文与前一块已润色尾段合并进 `<screen>` 只读参考槽，总长度不超过 `SCREEN_CHARS`。
fn merge_rolling_screen(base_screen: &str, prev_polished: &str) -> String {
    let prev = prev_polished.trim();
    if prev.is_empty() {
        return truncate_screen(base_screen, SCREEN_CHARS);
    }
    let prev_tail = tail_chars(prev, CHUNK_PREV_TAIL_CHARS);
    let base = truncate_screen(base_screen, CHUNK_BASE_SCREEN_CHARS);
    let combined = if base.is_empty() {
        format!("前文已口述内容（仅供参考术语和语境，不要重复输出）：\n{prev_tail}")
    } else {
        format!("{base}\n前文已口述内容（仅供参考术语和语境，不要重复输出）：\n{prev_tail}")
    };
    combined.chars().take(SCREEN_CHARS).collect()
}

impl PolishInput {
    pub fn new(
        scene: &'static str,
        level: &'static str,
        hotwords: &[String],
        note: &str,
        screen: &str,
        text: &str,
    ) -> Self {
        Self {
            scene,
            level,
            hotwords: hotwords.iter().take(MAX_HOTWORDS).cloned().collect(),
            note: note.trim().to_string(),
            screen: truncate_screen(screen, SCREEN_CHARS),
            intent: None,
            text: text.trim().to_string(),
        }
    }

    pub fn with_intent(mut self, editable: bool, selection: &str, target_lang: &'static str) -> Self {
        let selection = selection.trim();
        let mut kept: String = selection.chars().take(SELECTION_CHARS).collect();
        if kept.len() < selection.len() {
            kept.push('…');
        }
        self.intent = Some(IntentInput { editable, selection: kept, target_lang, forced: None });
        self
    }

    /// 指定意图，不让模型判断。只对带意图输入的整理有效。
    pub fn forcing(mut self, intent: Intent) -> Self {
        if let Some(input) = self.intent.as_mut() {
            input.forced = Some(intent);
        }
        self
    }

    /// 输出上限：整理结果不会比原文长多少，留出编号和标点的余量。带意图时结果可能是选中文字的改写、
    /// 译文或释义，按两者中较长的算，再多留一段给查词的释义。
    fn max_tokens(&self) -> usize {
        let chars = self.text.chars().count();
        match &self.intent {
            Some(intent) => chars.max(intent.selection.chars().count()) * 2 + 192,
            None => chars * 2 + 64,
        }
    }
}

/// 与推理进程通信的两端：命令逐行写入，回复按命令编号送回等待者。
#[derive(Clone)]
struct Link {
    commands: mpsc::UnboundedSender<String>,
    replies: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
}

struct Process {
    child: Child,
    plugin_id: String,
    model: PathBuf,
    on_gpu: bool,
    link: Link,
}

/// 上一次整理完成的结果。同一段话越说越长时，新一轮的输出多半以它开头。
pub struct Memo {
    model: PathBuf,
    head: String,
    body: String,
    tail: String,
    output: String,
}

#[derive(Default)]
struct Speculation {
    running: bool,
    latest: Option<(LocalModelSpec, PolishInput)>,
    /// 这次听写里模型没能加载。预先整理不再重试，等正式请求把错误报给用户。
    load_failed: bool,
}

/// `sayit-llm` 任务调度优先级：语音正式整理最高，输入法后台预热最低。
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TaskPriority {
    ImeWarmPrefix = 1,
    ImeRerank = 2,
    ImeCompletion = 3,
    ImeCorrection = 4,
    DictationSpeculative = 5,
    DictationFinal = 6,
}

#[derive(Clone)]
struct ActiveImeTask {
    req_id: u64,
    priority: TaskPriority,
    cancel_tx: mpsc::UnboundedSender<String>,
}

/// 进程内任务优先级仲裁器：语音任务无条件抢占并取消在途输入法任务，
/// 高优先级或更新的输入法任务取消旧输入法任务。
#[derive(Default)]
struct PriorityArbiter {
    active_dictation: AtomicUsize,
    active_ime: Mutex<Option<ActiveImeTask>>,
}

impl PriorityArbiter {
    fn enter_dictation(&self, priority: TaskPriority) -> DictationPriorityGuard<'_> {
        debug_assert!(priority >= TaskPriority::DictationSpeculative);
        // 在持有 active_ime 锁内更新计数并抢占取消在途输入法任务，
        // 与 try_enter_ime 锁内复查配合彻底消除并发竞态。
        let victim = {
            let mut slot = self.active_ime.lock().ok();
            self.active_dictation.fetch_add(1, Ordering::SeqCst);
            slot.as_mut().and_then(|s| {
                if s.as_ref().is_some_and(|task| task.priority < priority) {
                    s.take()
                } else {
                    None
                }
            })
        };
        if let Some(task) = victim {
            let _ = task
                .cancel_tx
                .send(json!({"op": "cancel", "target": task.req_id}).to_string());
        }
        DictationPriorityGuard { arbiter: self }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn try_enter_ime(
        &self,
        req_id: u64,
        priority: TaskPriority,
        cancel_tx: mpsc::UnboundedSender<String>,
    ) -> Option<ImeTaskGuard<'_>> {
        if self.active_dictation.load(Ordering::SeqCst) > 0 {
            return None;
        }
        let mut slot = self.active_ime.lock().ok()?;
        // 持锁后再次复查 active_dictation，防止在加锁间隙已有语音听写进入。
        if self.active_dictation.load(Ordering::SeqCst) > 0 {
            return None;
        }
        if let Some(current) = slot.as_ref() {
            if current.priority > priority {
                return None;
            }
            let _ = current
                .cancel_tx
                .send(json!({"op": "cancel", "target": current.req_id}).to_string());
        }
        *slot = Some(ActiveImeTask {
            req_id,
            priority,
            cancel_tx,
        });
        Some(ImeTaskGuard {
            arbiter: self,
            req_id,
        })
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn has_active_dictation(&self) -> bool {
        self.active_dictation.load(Ordering::Acquire) > 0
    }
}

struct DictationPriorityGuard<'a> {
    arbiter: &'a PriorityArbiter,
}

impl Drop for DictationPriorityGuard<'_> {
    fn drop(&mut self) {
        self.arbiter.active_dictation.fetch_sub(1, Ordering::SeqCst);
    }
}

struct RuntimeDictationGuard<'a> {
    runtime: &'a Runtime,
    guard: Option<DictationPriorityGuard<'a>>,
}

impl Drop for RuntimeDictationGuard<'_> {
    fn drop(&mut self) {
        self.guard.take();
        if self.runtime.arbiter.active_dictation.load(Ordering::SeqCst) == 0 {
            self.runtime.reclaim_pending_after_idle();
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
struct ImeTaskGuard<'a> {
    arbiter: &'a PriorityArbiter,
    req_id: u64,
}

impl Drop for ImeTaskGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.arbiter.active_ime.lock() {
            if slot.as_ref().is_some_and(|t| t.req_id == self.req_id) {
                *slot = None;
            }
        }
    }
}

struct Runtime {
    process: tokio::sync::Mutex<Option<Process>>,
    /// 输入法专属轻量模型（如 `SayIt-IME-v1.1-0.6B`）独立进程：与听写润色模型互不抢占、无需常驻大模型。
    ime_process: tokio::sync::Mutex<Option<Process>>,
    memo: Mutex<Option<Memo>>,
    speculation: Mutex<Speculation>,
    next_id: AtomicU64,
    last_used: Mutex<Instant>,
    resident: Mutex<Resident>,
    /// 推理期间收到「取消常驻/立即释放」请求的模型 ID 集合，待活跃推理归零后立即自动回收。
    pending_release: Mutex<HashSet<String>>,
    arbiter: PriorityArbiter,
    #[cfg_attr(not(windows), allow(dead_code))]
    ime_arbiter: PriorityArbiter,
    asr_gpu: Mutex<AsrGpu>,
    metrics: Mutex<DiagnosticMetrics>,
    /// 进程内标记：最近一次推理或健康探针发现 Windows WDDM 将专用显存换出到了共享系统内存。
    vram_demoted: AtomicBool,
}

const MAX_RUN_SAMPLES: usize = 10;

#[derive(Clone, Debug, Default)]
struct LoadSample {
    plugin_id: String,
    gpu: bool,
    gpu_device: Option<String>,
    gpu_total_mb: u64,
    gpu_free_mb: u64,
    load_ms: u64,
}

#[derive(Clone, Debug)]
struct RunSample {
    plugin_id: String,
    prompt_tokens: u64,
    prompt_evaluated: u64,
    output_tokens: u64,
    forward_passes: u64,
    prompt_ms: f64,
    generate_ms: f64,
}

#[derive(Default)]
struct DiagnosticMetrics {
    last_load: Option<LoadSample>,
    recent_runs: VecDeque<RunSample>,
}

/// 供诊断摘要与诊断包读取最近加载与正式润色性能统计（纯数字与设备名，不含任何用户文本）。
pub fn diagnostic_metrics() -> Value {
    let Ok(metrics) = runtime().metrics.lock() else {
        return json!({});
    };
    let last_load = metrics.last_load.as_ref().map(|sample| {
        json!({
            "pluginId": sample.plugin_id,
            "gpu": sample.gpu,
            "gpuDevice": sample.gpu_device,
            "gpuTotalMb": sample.gpu_total_mb,
            "gpuFreeMb": sample.gpu_free_mb,
            "loadMs": sample.load_ms,
        })
    });
    let recent_runs: Vec<Value> = metrics
        .recent_runs
        .iter()
        .map(|run| {
            let tok_per_sec = if run.generate_ms > 0.0 {
                Some(((run.output_tokens as f64) * 1000.0 / run.generate_ms * 10.0).round() / 10.0)
            } else {
                None
            };
            json!({
                "pluginId": run.plugin_id,
                "promptTokens": run.prompt_tokens,
                "promptEvaluated": run.prompt_evaluated,
                "outputTokens": run.output_tokens,
                "forwardPasses": run.forward_passes,
                "promptMs": run.prompt_ms.round(),
                "generateMs": run.generate_ms.round(),
                "tokensPerSec": tok_per_sec,
            })
        })
        .collect();
    json!({
        "lastLoad": last_load,
        "recentRuns": recent_runs,
    })
}

/// 本地识别在显卡上运行的次数，以及把这件事告诉听写整理进程的通道。
/// 计数和通知放在同一把锁里，开始与结束的消息不会乱序。
#[derive(Default)]
struct AsrGpu {
    running: usize,
    notify: Option<mpsc::UnboundedSender<String>>,
}

impl AsrGpu {
    fn send(&self) {
        if let Some(notify) = &self.notify {
            // 推理进程已退出时发不出去，下次启动时会按当前计数重发。
            let _ = notify.send(json!({"op":"asrGpu","busy":self.running > 0}).to_string());
        }
    }
}

/// 持有期间本地识别正在显卡上运行，听写整理进程的预先整理在块间暂停让路；
/// 正式整理不受影响。共用显卡时两边同时跑会把识别拖慢好几倍，而识别在松手后的关键路径上。
pub struct AsrGpuTurn(());

pub fn asr_gpu_turn() -> AsrGpuTurn {
    if let Ok(mut gpu) = runtime().asr_gpu.lock() {
        gpu.running += 1;
        if gpu.running == 1 {
            gpu.send();
        }
    }
    AsrGpuTurn(())
}

impl Drop for AsrGpuTurn {
    fn drop(&mut self) {
        if let Ok(mut gpu) = runtime().asr_gpu.lock() {
            gpu.running -= 1;
            if gpu.running == 0 {
                gpu.send();
            }
        }
    }
}

/// 用户要求常驻的模型包：加载着就不因闲置回收。
#[derive(Default)]
struct Resident {
    plugin_id: Option<String>,
    loading: bool,
    load_error: Option<String>,
}

impl Runtime {
    fn new() -> Self {
        Self {
            process: tokio::sync::Mutex::new(None),
            ime_process: tokio::sync::Mutex::new(None),
            memo: Mutex::new(None),
            speculation: Mutex::new(Speculation::default()),
            next_id: AtomicU64::new(1),
            last_used: Mutex::new(Instant::now()),
            resident: Mutex::default(),
            pending_release: Mutex::default(),
            arbiter: PriorityArbiter::default(),
            ime_arbiter: PriorityArbiter::default(),
            asr_gpu: Mutex::default(),
            metrics: Mutex::default(),
            vram_demoted: AtomicBool::new(false),
        }
    }

    fn enter_dictation(&self, priority: TaskPriority) -> RuntimeDictationGuard<'_> {
        RuntimeDictationGuard {
            runtime: self,
            guard: Some(self.arbiter.enter_dictation(priority)),
        }
    }

    fn has_loaded_plugin(&self, plugin_id: &str) -> bool {
        self.process.try_lock().is_ok_and(|mut slot| {
            slot.as_mut().is_some_and(|process| {
                process.plugin_id == plugin_id && matches!(process.child.try_wait(), Ok(None))
            })
        })
    }

    fn clear_pending_release(&self, plugin_id: Option<&str>) {
        if let Ok(mut pending) = self.pending_release.lock() {
            match plugin_id {
                Some(id) => {
                    pending.remove(id);
                }
                None => pending.clear(),
            }
        }
    }

    fn try_take_pending_process_if_idle(&self, target_id: Option<&str>) -> Option<Option<Process>> {
        if self.arbiter.active_dictation.load(Ordering::SeqCst) > 0 {
            return None;
        }
        let mut slot = self.process.try_lock().ok()?;
        if self.arbiter.active_dictation.load(Ordering::SeqCst) > 0 {
            return None;
        }
        let process = {
            let mut pending = self.pending_release.lock().ok()?;
            let should_take = slot
                .as_ref()
                .is_some_and(|process| pending.contains(&process.plugin_id));
            if should_take {
                pending.clear();
                slot.take()
            } else {
                if let Some(id) = target_id {
                    pending.remove(id);
                }
                let loaded_id = slot.as_ref().map(|process| process.plugin_id.as_str());
                pending.retain(|id| loaded_id == Some(id.as_str()));
                None
            }
        };
        drop(slot);
        if process.is_some() {
            self.vram_demoted.store(false, Ordering::Release);
        }
        Some(process)
    }

    fn request_release_when_idle(&self, plugin_id: &str) -> bool {
        if let Ok(mut resident) = self.resident.lock() {
            if resident.plugin_id.as_deref() == Some(plugin_id) {
                *resident = Resident::default();
            }
        }
        if let Ok(mut speculation) = self.speculation.lock() {
            if speculation
                .latest
                .as_ref()
                .is_some_and(|(spec, _)| spec.plugin_id == plugin_id)
            {
                speculation.latest = None;
            }
        }
        if let Ok(mut pending) = self.pending_release.lock() {
            pending.insert(plugin_id.to_owned());
        }
        std::sync::atomic::fence(Ordering::SeqCst);
        match self.try_take_pending_process_if_idle(Some(plugin_id)) {
            Some(process) => {
                terminate_process_sync(process);
                true
            }
            None => false,
        }
    }

    fn reclaim_pending_after_idle(&self) {
        let has_pending = self
            .pending_release
            .lock()
            .ok()
            .is_some_and(|pending| !pending.is_empty());
        if !has_pending {
            return;
        }
        match self.try_take_pending_process_if_idle(None) {
            Some(Some(mut process)) => {
                let _ = process.child.start_kill();
                crate::async_rt::spawn(async move {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(3), process.child.wait()).await;
                });
            }
            Some(None) => {}
            None => {
                if self.arbiter.active_dictation.load(Ordering::SeqCst) == 0
                    && std::ptr::eq(self, runtime())
                {
                    crate::async_rt::spawn(reclaim_pending_when_idle_async());
                }
            }
        }
    }
}

async fn reclaim_pending_when_idle_async() {
    let rt = runtime();
    let has_pending = rt
        .pending_release
        .lock()
        .ok()
        .is_some_and(|pending| !pending.is_empty());
    if !has_pending || rt.arbiter.active_dictation.load(Ordering::SeqCst) > 0 {
        return;
    }
    let mut slot = rt.process.lock().await;
    if rt.arbiter.active_dictation.load(Ordering::SeqCst) > 0 {
        return;
    }
    let process = if let Ok(mut pending) = rt.pending_release.lock() {
        let should_take = slot
            .as_ref()
            .is_some_and(|process| pending.contains(&process.plugin_id));
        if should_take {
            pending.clear();
            slot.take()
        } else {
            let loaded_id = slot.as_ref().map(|process| process.plugin_id.as_str());
            pending.retain(|id| loaded_id == Some(id.as_str()));
            None
        }
    } else {
        None
    };
    drop(slot);
    if let Some(mut process) = process {
        rt.vram_demoted.store(false, Ordering::Release);
        let _ = process.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(3), process.child.wait()).await;
    }
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(Runtime::new)
}

fn model_path(spec: &LocalModelSpec) -> Result<PathBuf, String> {
    let file = spec
        .params
        .get("model")
        .and_then(Value::as_str)
        .ok_or("本地整理模型缺少模型文件")?;
    Ok(spec.model_dir.join(file))
}

/// 推理线程数。显卡上线程只负责喂数据；处理器上按物理核估算并留出一半给识别和系统。
fn inference_threads() -> usize {
    let logical = std::thread::available_parallelism().map_or(4, usize::from);
    (logical / 2).clamp(2, 8)
}

/// 发出一条命令并等它的回复。调用方中途放弃等待（用户取消、跳过、超时）时点名让推理进程停下这一条。
async fn send(link: &Link, command: Value) -> Result<Value, String> {
    let id = runtime().next_id.fetch_add(1, Ordering::Relaxed);
    send_with_id(link, id, command).await
}

async fn send_with_id(link: &Link, id: u64, mut command: Value) -> Result<Value, String> {
    struct Withdraw<'a> {
        link: &'a Link,
        id: u64,
        answered: bool,
    }
    impl Drop for Withdraw<'_> {
        fn drop(&mut self) {
            if !self.answered {
                if let Ok(mut replies) = self.link.replies.lock() {
                    replies.remove(&self.id);
                }
                let _ = self
                    .link
                    .commands
                    .send(json!({"op":"cancel","target":self.id}).to_string());
            }
        }
    }
    command["id"] = json!(id);
    let (sender, receiver) = oneshot::channel();
    link.replies
        .lock()
        .map_err(|_| "本地整理模型状态锁失败")?
        .insert(id, sender);
    let mut withdraw = Withdraw {
        link,
        id,
        answered: false,
    };
    link.commands
        .send(command.to_string())
        .map_err(|_| "本地整理模型进程已退出")?;
    let reply = receiver.await.map_err(|_| "本地整理模型进程已退出")?;
    withdraw.answered = true;
    match reply.get("error").and_then(Value::as_str) {
        Some(error) => Err(error.to_string()),
        None => Ok(reply),
    }
}

/// 非阻塞检查已驻留的 `sayit-llm` 进程（绝不触发冷加载）。
/// 当 `require_gpu` 为真时仅在 GPU/Apple Silicon 就绪时返回句柄，避免纯 CPU 环境下拖慢输入。
#[cfg_attr(not(windows), allow(dead_code))]
fn get_ready_link(require_gpu: bool) -> Option<Link> {
    let mut slot = runtime().process.try_lock().ok()?;
    let process = slot.as_mut()?;
    if !matches!(process.child.try_wait(), Ok(None)) {
        return None;
    }
    if require_gpu && !process.on_gpu {
        return None;
    }
    Some(process.link.clone())
}

/// 非阻塞获取输入法可用的推理句柄：优先使用已加载的专属轻量输入法进程（不受语音听写抢占），
/// 未加载时回退到已驻留的听写整理模型进程。返回 `(link, is_dedicated)`。
#[cfg_attr(not(windows), allow(dead_code))]
fn get_ime_ready_link(require_gpu: bool) -> Option<(Link, bool)> {
    if let Ok(mut slot) = runtime().ime_process.try_lock() {
        if let Some(process) = slot.as_mut() {
            if matches!(process.child.try_wait(), Ok(None)) && (!require_gpu || process.on_gpu) {
                return Some((process.link.clone(), true));
            }
        }
    }
    if runtime().arbiter.has_active_dictation() {
        return None;
    }
    get_ready_link(require_gpu).map(|link| (link, false))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn ime_arbiter_for(is_dedicated: bool) -> &'static PriorityArbiter {
    if is_dedicated {
        &runtime().ime_arbiter
    } else {
        &runtime().arbiter
    }
}

/// 查询当前已加载的专属轻量输入法模型名称与是否运行在 GPU 上（非阻塞）。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn active_ime_model_name() -> Option<(String, bool)> {
    let mut slot = runtime().ime_process.try_lock().ok()?;
    let process = slot.as_mut()?;
    if !matches!(process.child.try_wait(), Ok(None)) {
        return None;
    }
    Some((process.plugin_id.clone(), process.on_gpu))
}

/// 加载并常驻专属轻量输入法模型（独立 `sayit-llm` 子进程，2048 上下文、低显存占用）。
#[cfg_attr(not(windows), allow(dead_code))]
pub async fn ensure_ime_model_loaded(model: PathBuf) -> Result<(String, bool), String> {
    let mut slot = runtime().ime_process.lock().await;
    let reusable = slot
        .as_mut()
        .is_some_and(|process| process.model == model && matches!(process.child.try_wait(), Ok(None)));
    if !reusable {
        *slot = None;
        let model_name = model
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("SayIt-IME")
            .to_string();
        *slot = Some(
            spawn_process(
                model_name,
                model,
                IME_CONTEXT_TOKENS,
                DRAFT_TOKENS,
                "imeLlm.loaded",
            )
            .await?,
        );
    }
    let process = slot.as_ref().expect("上面刚确保输入法模型进程存在");
    Ok((process.plugin_id.clone(), process.on_gpu))
}

/// 同步释放专属轻量输入法模型进程并回收显存。
pub fn release_ime_model() {
    let process = std::thread::scope(|scope| {
        scope
            .spawn(|| runtime().ime_process.blocking_lock().take())
            .join()
            .ok()
            .flatten()
    });
    terminate_process_sync(process);
}

/// 供输入法自动增强（重排/续写/前缀预热）判断是否已有 GPU 本地模型就绪驻留。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_ime_gpu_ready() -> bool {
    get_ime_ready_link(true).is_some()
}

/// 供输入法主动快捷键纠错判断是否已有本地模型进程就绪驻留（不冷加载）。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_ime_model_ready() -> bool {
    get_ime_ready_link(false).is_some()
}

/// 低优先级预热屏幕上下文前缀状态快照（仅 GPU 就绪驻留时执行，不刷新闲置回收时间戳以外的资源占用）。
#[cfg_attr(not(windows), allow(dead_code))]
pub async fn warm_ime_prefix(prefix_key: String, prefix: String) -> Result<bool, String> {
    let Some((link, is_dedicated)) = get_ime_ready_link(true) else {
        return Ok(false);
    };
    let req_id = runtime().next_id.fetch_add(1, Ordering::Relaxed);
    let Some(_guard) =
        ime_arbiter_for(is_dedicated).try_enter_ime(req_id, TaskPriority::ImeWarmPrefix, link.commands.clone())
    else {
        return Ok(false);
    };
    let reply = match tokio::time::timeout(
        Duration::from_millis(2_500),
        send_with_id(
            &link,
            req_id,
            json!({
                "op": "warm_prefix",
                "prefixKey": prefix_key,
                "prefix": prefix,
                "speculative": true,
            }),
        ),
    )
    .await
    {
        Ok(res) => res?,
        Err(_) => return Ok(false),
    };
    Ok(reply["cancelled"].as_bool() != Some(true))
}

/// 复用屏幕前缀状态快照对 Top-K 候选执行单次前向平均 logprob 打分。
/// 仅在模型已在 GPU/Apple Silicon 就绪驻留且无语音抢占时运行；超时或被抢占直接返回 `Ok(None)`。
#[cfg_attr(not(windows), allow(dead_code))]
pub async fn score_ime_candidates(
    prefix_key: Option<String>,
    screen_prefix: Option<String>,
    prefix: String,
    candidates: Vec<String>,
    timeout: Duration,
) -> Result<Option<Vec<f32>>, String> {
    if candidates.is_empty() {
        return Ok(None);
    }
    let Some((link, is_dedicated)) = get_ime_ready_link(true) else {
        return Ok(None);
    };
    let req_id = runtime().next_id.fetch_add(1, Ordering::Relaxed);
    let Some(_guard) =
        ime_arbiter_for(is_dedicated).try_enter_ime(req_id, TaskPriority::ImeRerank, link.commands.clone())
    else {
        return Ok(None);
    };
    let reply = match tokio::time::timeout(
        timeout,
        send_with_id(
            &link,
            req_id,
            json!({
                "op": "score",
                "prefixKey": prefix_key,
                "screenPrefix": screen_prefix,
                "prefix": prefix,
                "candidates": candidates,
                "speculative": true,
            }),
        ),
    )
    .await
    {
        Ok(res) => res?,
        Err(_) => return Ok(None),
    };
    if reply["cancelled"].as_bool() == Some(true) {
        return Ok(None);
    }
    let scores = reply["scores"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_f64().map(|f| f as f32).unwrap_or(f32::NEG_INFINITY))
                .collect::<Vec<f32>>()
        })
        .unwrap_or_default();
    if scores.len() != candidates.len() {
        return Ok(None);
    }
    Ok(Some(scores))
}

/// 复用屏幕前缀快照执行极短句末灰字续写（12~24 token + 停用标点截断，仅 GPU 驻留时触发）。
#[cfg_attr(not(windows), allow(dead_code))]
pub async fn complete_ime_text(
    prefix_key: Option<String>,
    head: String,
    body: String,
    tail: String,
    max_tokens: usize,
    stop: Vec<String>,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let Some((link, is_dedicated)) = get_ime_ready_link(true) else {
        return Ok(None);
    };
    let req_id = runtime().next_id.fetch_add(1, Ordering::Relaxed);
    let Some(_guard) =
        ime_arbiter_for(is_dedicated).try_enter_ime(req_id, TaskPriority::ImeCompletion, link.commands.clone())
    else {
        return Ok(None);
    };
    let reply = match tokio::time::timeout(
        timeout,
        send_with_id(
            &link,
            req_id,
            json!({
                "op": "run",
                "head": head,
                "body": body,
                "tail": tail,
                "source": "",
                "previous": "",
                "maxTokens": max_tokens.clamp(8, 32),
                "speculative": true,
                "stop": stop,
                "prefixKey": prefix_key,
                "ime": true,
            }),
        ),
    )
    .await
    {
        Ok(res) => res?,
        Err(_) => return Ok(None),
    };
    if reply["cancelled"].as_bool() == Some(true) {
        return Ok(None);
    }
    let text = reply["text"].as_str().unwrap_or_default().to_string();
    Ok((!text.trim().is_empty()).then_some(text))
}

/// 用户主动按快捷键触发的错拼音/同音专词整句纠错（高于自动重排与续写，低于语音听写，不冷加载）。
#[cfg_attr(not(windows), allow(dead_code))]
pub async fn correct_ime_sentence(
    prefix_key: Option<String>,
    head: String,
    body: String,
    tail: String,
    max_tokens: usize,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let Some((link, is_dedicated)) = get_ime_ready_link(false) else {
        return Ok(None);
    };
    let req_id = runtime().next_id.fetch_add(1, Ordering::Relaxed);
    let Some(_guard) =
        ime_arbiter_for(is_dedicated).try_enter_ime(req_id, TaskPriority::ImeCorrection, link.commands.clone())
    else {
        return Ok(None);
    };
    let reply = match tokio::time::timeout(
        timeout,
        send_with_id(
            &link,
            req_id,
            json!({
                "op": "run",
                "head": head,
                "body": body,
                "tail": tail,
                "source": "",
                "previous": "",
                "maxTokens": max_tokens.clamp(16, 128),
                "speculative": true,
                "stop": ["\n", "<|im_end|>"],
                "prefixKey": prefix_key,
                "ime": true,
            }),
        ),
    )
    .await
    {
        Ok(res) => res?,
        Err(_) => return Ok(None),
    };
    if reply["cancelled"].as_bool() == Some(true) {
        return Ok(None);
    }
    let text = reply["text"].as_str().unwrap_or_default().trim().to_string();
    Ok((!text.is_empty()).then_some(text))
}

async fn spawn(spec: &LocalModelSpec) -> Result<Process, String> {
    let model = model_path(spec)?;
    spawn_process(
        spec.plugin_id.clone(),
        model,
        CONTEXT_TOKENS,
        DRAFT_TOKENS,
        "localLlm.loaded",
    )
    .await
}

async fn spawn_process(
    plugin_id: String,
    model: PathBuf,
    context_tokens: u64,
    draft_tokens: u64,
    log_event: &'static str,
) -> Result<Process, String> {
    let engine = ENGINE_PATH.get().ok_or("本地整理模型的推理程序未配置")?;
    // 推理程序要用 Vulkan 运行库（随显卡驱动安装），缺了它一初始化就会崩溃。
    #[cfg(windows)]
    if !std::env::var_os("SystemRoot")
        .is_some_and(|root| PathBuf::from(root).join("System32").join("vulkan-1.dll").is_file())
    {
        return Err("这台电脑没有 Vulkan 运行库（通常随显卡驱动安装），本地整理模型无法运行".into());
    }
    let mut command = Command::new(engine);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动本地整理模型失败：{error}"))?;
    let mut stdin = child.stdin.take().ok_or("本地整理模型进程没有输入管道")?;
    let stdout = child.stdout.take().ok_or("本地整理模型进程没有输出管道")?;
    let stderr = child.stderr.take().ok_or("本地整理模型进程没有错误输出管道")?;
    // 推理库只把警告和错误写到这里，比如显存不够时的原因。使用 engineLog 键避免被通用 message 脱敏规则误杀，同时脱敏路径中的本机用户名。
    crate::async_rt::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            crate::application::diagnostics::event(
                "warn",
                "localLlm.engine",
                json!({"engineLog": crate::application::diagnostics::redact_paths(trimmed)}),
            );
        }
    });
    let (commands, mut queue) = mpsc::unbounded_channel::<String>();
    crate::async_rt::spawn(async move {
        while let Some(line) = queue.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err()
                || stdin.write_all(b"\n").await.is_err()
                || stdin.flush().await.is_err()
            {
                break;
            }
        }
    });
    let replies: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>> = Arc::default();
    let reader_replies = replies.clone();
    crate::async_rt::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let waiting = reply["id"]
                .as_u64()
                .and_then(|id| reader_replies.lock().ok()?.remove(&id));
            if let Some(waiting) = waiting {
                let _ = waiting.send(reply);
            }
        }
        // 进程退出：丢掉发送端，仍在等回复的请求随之收到「进程已退出」。
        if let Ok(mut waiting) = reader_replies.lock() {
            waiting.clear();
        }
    });
    let link = Link { commands, replies };
    let loaded = send(
        &link,
        json!({
            "op": "load",
            "model": model.to_string_lossy(),
            "gpu": true,
            "threads": inference_threads(),
            "contextTokens": context_tokens,
            "draftTokens": draft_tokens,
        }),
    )
    .await?;
    let on_gpu = loaded["gpu"].as_bool() == Some(true);
    let gpu_device = loaded["gpuDevice"].as_str().map(str::to_string);
    let gpu_total_mb = loaded["gpuTotalMb"].as_u64().unwrap_or(0);
    let gpu_free_mb = loaded["gpuFreeMb"].as_u64().unwrap_or(0);
    let gpu_local_used_mb = loaded["gpuLocalUsedMb"].as_u64().unwrap_or(0);
    let gpu_non_local_used_mb = loaded["gpuNonLocalUsedMb"].as_u64().unwrap_or(0);
    let vram_reserved_mb = loaded["vramReservedMb"].as_u64().unwrap_or(0);
    let load_ms = loaded["loadMs"].as_u64().unwrap_or(0);
    if log_event == "localLlm.loaded" {
        runtime().vram_demoted.store(false, Ordering::Release);
        if let Ok(mut metrics) = runtime().metrics.lock() {
            metrics.last_load = Some(LoadSample {
                plugin_id: plugin_id.clone(),
                gpu: on_gpu,
                gpu_device: gpu_device.clone(),
                gpu_total_mb,
                gpu_free_mb,
                load_ms,
            });
        }
    }
    crate::application::diagnostics::event(
        "info",
        log_event,
        json!({
            "pluginId": plugin_id,
            "loadMs": load_ms,
            "stagesMs": loaded["stagesMs"],
            "gpu": on_gpu,
            "gpuDevice": gpu_device,
            "gpuTotalMb": gpu_total_mb,
            "gpuFreeMb": gpu_free_mb,
            "gpuLocalUsedMb": gpu_local_used_mb,
            "gpuNonLocalUsedMb": gpu_non_local_used_mb,
            "vramReservedMb": vram_reserved_mb,
        }),
    );
    Ok(Process {
        child,
        plugin_id,
        model,
        on_gpu,
        link,
    })
}

/// 保证进程在跑且加载的是这个模型，返回通信句柄和模型是否在显卡上。
async fn ensure_loaded(spec: &LocalModelSpec) -> Result<(Link, bool), String> {
    let mut slot = runtime().process.lock().await;
    let model = model_path(spec)?;
    let reusable = slot
        .as_mut()
        .is_some_and(|process| process.model == model && matches!(process.child.try_wait(), Ok(None)));
    if let Ok(mut last_used) = runtime().last_used.lock() {
        *last_used = Instant::now();
    }
    if !reusable {
        *slot = None;
        let process = spawn(spec).await?;
        if let Ok(mut gpu) = runtime().asr_gpu.lock() {
            gpu.notify = Some(process.link.commands.clone());
            if gpu.running > 0 {
                gpu.send();
            }
        }
        *slot = Some(process);
        ensure_idle_reaper_running();
    }
    let process = slot.as_ref().expect("上面刚确保进程存在");
    Ok((process.link.clone(), process.on_gpu))
}

static IDLE_REAPER_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct IdleReaperGuard(bool);
impl IdleReaperGuard {
    fn disarm(&mut self) {
        self.0 = false;
    }
}
impl Drop for IdleReaperGuard {
    fn drop(&mut self) {
        if self.0 {
            IDLE_REAPER_RUNNING.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}

fn ensure_idle_reaper_running() {
    if IDLE_REAPER_RUNNING
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_ok()
    {
        crate::async_rt::spawn(release_when_idle());
    }
}

/// 进程级单实例闲置回收器：闲置满 `LINGER` 且未配置常驻时结束本地推理子进程。
async fn release_when_idle() {
    let mut guard = IdleReaperGuard(true);
    loop {
        let idle = runtime()
            .last_used
            .lock()
            .map_or(LINGER, |last_used| last_used.elapsed());
        if idle < LINGER {
            tokio::time::sleep(LINGER - idle).await;
            continue;
        }
        let mut process = runtime().process.lock().await;
        if process.is_none() {
            // 在持有 process 锁期间清零标记并解除 Drop 守卫，防止退出后覆写新回收器的运行标志。
            IDLE_REAPER_RUNNING.store(false, std::sync::atomic::Ordering::Release);
            guard.disarm();
            return;
        }
        // 等锁的这会儿可能刚好又有人用上了。
        let still_idle = runtime()
            .last_used
            .lock()
            .map_or(true, |last_used| last_used.elapsed() >= LINGER);
        if !still_idle {
            continue;
        }
        let resident = runtime().resident.lock().ok().and_then(|resident| resident.plugin_id.clone());
        if process.as_ref().is_some_and(|process| resident.as_deref() == Some(&process.plugin_id)) {
            drop(process);
            tokio::time::sleep(LINGER).await;
            continue;
        }
        // 丢掉句柄即结束进程，显存随之释放；同样在锁内清零标志并解除 Drop 守卫，保证与 ensure_loaded 原子交接。
        *process = None;
        runtime().clear_pending_release(None);
        IDLE_REAPER_RUNNING.store(false, std::sync::atomic::Ordering::Release);
        guard.disarm();
        return;
    }
}

/// 上一版原文里有多少成还留在这一版里（按相邻两字计）。不看位置：本地识别松手后会把最后一段整段重识别，
/// 开头常常改掉一个字或标点，只比开头会把几乎相同的上一版结果整份丢掉，最后一遍只能逐字重写。
fn retained_ratio(previous: &str, current: &str) -> f64 {
    let pairs = |text: &str| {
        let chars: Vec<char> = text.chars().collect();
        let mut counts = std::collections::HashMap::<(char, char), usize>::new();
        for pair in chars.windows(2) {
            *counts.entry((pair[0], pair[1])).or_default() += 1;
        }
        counts
    };
    let old = pairs(previous);
    let total: usize = old.values().sum();
    if total == 0 {
        return 0.0;
    }
    let new = pairs(current);
    let kept: usize = old.iter().map(|(pair, count)| (*count).min(new.get(pair).copied().unwrap_or(0))).sum();
    kept as f64 / total as f64
}

/// 返回 `None` 表示这次整理被推理进程中途放弃（预先整理遇到正式请求）。
/// 指定了意图时标签接在提示词末尾，输出里不再有标签。
async fn run(
    spec: &LocalModelSpec,
    input: &PolishInput,
    speculative: bool,
) -> Result<Option<String>, String> {
    let (head, body) = input.prompt();
    let adaptive = supports_adaptive_think(spec);
    let forced = input.intent.as_ref().and_then(|intent| intent.forced);
    let tail = polish_tail(input.intent.as_ref(), adaptive);
    let max_tokens = input.max_tokens() + if adaptive && forced.is_none() { 64 } else { 0 };
    let model = model_path(spec)?;
    let previous = {
        let memo = runtime().memo.lock().map_err(|_| "本地整理模型状态锁失败")?;
        match memo.as_ref().filter(|memo| memo.model == model) {
            Some(memo) if memo.head == head && memo.body == body && memo.tail == tail => {
                return Ok(Some(memo.output.clone()));
            }
            // 上一版原文有一半以上还在，才值得拿它的结果当草稿；不是同一段话时不用。
            Some(memo) if retained_ratio(&memo.body, &body) >= 0.5 => {
                memo.output.clone()
            }
            _ => String::new(),
        }
    };
    let (link, _) = ensure_loaded(spec).await?;
    let reply = match tokio::time::timeout(
        REQUEST_TIMEOUT,
        send(
            &link,
            json!({
                "op": "run",
                "head": head,
                "body": body,
                "tail": tail,
                // 有选中文字时结果多半照抄它（改写、加标点），否则照抄口述原文。
                "source": input
                    .intent
                    .as_ref()
                    .filter(|intent| !intent.selection.is_empty())
                    .map_or(&body, |intent| &intent.selection),
                "previous": previous,
                "maxTokens": max_tokens,
                "speculative": speculative,
            }),
        ),
    )
    .await
    {
        Ok(reply) => reply?,
        Err(_) => {
            // 卡住的进程留着也没用，结束它，下次重新加载。
            *runtime().process.lock().await = None;
            return Err("本地整理模型超时没有返回".into());
        }
    };
    if reply["cancelled"].as_bool() == Some(true) {
        return Ok(None);
    }
    // 保留引擎原始输出写入缓存，让 v12 开头 `\n</think>\n<dictate>` 与下一轮草稿 token 对齐；
    // 面向调用方的修剪由 `parse_output` 统一完成。
    let output = reply["text"].as_str().unwrap_or_default().to_string();
    let prompt_tokens = reply["promptTokens"].as_u64().unwrap_or(0);
    let prompt_evaluated = reply["promptEvaluated"].as_u64().unwrap_or(0);
    let output_tokens = reply["outputTokens"].as_u64().unwrap_or(0);
    let forward_passes = reply["forwardPasses"].as_u64().unwrap_or(0);
    let prompt_ms = reply["promptMs"].as_f64().unwrap_or(0.0);
    let generate_ms = reply["generateMs"].as_f64().unwrap_or(0.0);
    let vram_demoted = reply["vramDemoted"].as_bool() == Some(true);
    if vram_demoted {
        runtime().vram_demoted.store(true, Ordering::Release);
        crate::application::diagnostics::event(
            "warn",
            "localLlm.vramDemoted",
            json!({
                "pluginId": spec.plugin_id,
                "gpuLocalUsedMb": reply["gpuLocalUsedMb"].as_u64().unwrap_or(0),
                "gpuNonLocalUsedMb": reply["gpuNonLocalUsedMb"].as_u64().unwrap_or(0),
                "generateMs": generate_ms,
            }),
        );
    }
    crate::application::diagnostics::event(
        "info",
        "localLlm.run",
        json!({
            "pluginId": spec.plugin_id,
            "speculative": speculative,
            "promptTokens": prompt_tokens,
            "promptEvaluated": prompt_evaluated,
            "outputTokens": output_tokens,
            "forwardPasses": forward_passes,
            "promptMs": prompt_ms,
            "generateMs": generate_ms,
            "previousChars": previous.chars().count(),
            "vramDemoted": vram_demoted,
        }),
    );
    if !speculative {
        if let Ok(mut metrics) = runtime().metrics.lock() {
            if metrics.recent_runs.len() >= MAX_RUN_SAMPLES {
                metrics.recent_runs.pop_front();
            }
            metrics.recent_runs.push_back(RunSample {
                plugin_id: spec.plugin_id.clone(),
                prompt_tokens,
                prompt_evaluated,
                output_tokens,
                forward_passes,
                prompt_ms,
                generate_ms,
            });
        }
    }
    if let Ok(mut memo) = runtime().memo.lock() {
        *memo = Some(Memo {
            model,
            head,
            body,
            tail,
            output: output.clone(),
        });
    }
    Ok(Some(output))
}

async fn run_task(
    spec: &LocalModelSpec,
    head: String,
    body: String,
    tail: String,
    source: &str,
    max_tokens: usize,
) -> Result<String, String> {
    let _dictation_guard = runtime().enter_dictation(TaskPriority::DictationFinal);
    if let Ok(mut speculation) = runtime().speculation.lock() {
        speculation.latest = None;
    }
    let (link, _) = ensure_loaded(spec).await?;
    let reply = match tokio::time::timeout(
        REQUEST_TIMEOUT,
        send(
            &link,
            json!({
                "op": "run",
                "head": head,
                "body": body,
                "tail": tail,
                "source": source,
                "previous": "",
                "maxTokens": max_tokens,
                "speculative": false,
            }),
        ),
    )
    .await
    {
        Ok(reply) => reply?,
        Err(_) => {
            *runtime().process.lock().await = None;
            return Err("本地模型超时没有返回".into());
        }
    };
    if reply["cancelled"].as_bool() == Some(true) {
        return Err("本地任务已取消".into());
    }
    Ok(reply["text"].as_str().unwrap_or_default().trim().to_string())
}

/// 整理一段听写原文。输入带意图时，结果里是模型判断的意图。
/// 对超出本地模型舒适区长度的纯听写，自动按句界与话题分块并经 `<screen>` 滚动传入前文尾段，防止长文吞句。
pub async fn polish(spec: &LocalModelSpec, input: &PolishInput) -> Result<Polished, String> {
    let _dictation_guard = runtime().enter_dictation(TaskPriority::DictationFinal);
    // 正式请求到了，排队等着的预先整理不用再跑；正在跑的那次，推理进程收到这条命令就会停下。
    if let Ok(mut speculation) = runtime().speculation.lock() {
        speculation.latest = None;
    }
    if should_chunk_dictation(spec, input) {
        let chunks = chunk_dictation_text(&input.text);
        if chunks.len() >= 2 {
            let adaptive = supports_adaptive_think(spec);
            let mut outputs = Vec::with_capacity(chunks.len());
            let mut prev_tail_source = String::new();
            for chunk in chunks {
                let mut chunk_input = input.clone();
                chunk_input.text = chunk;
                chunk_input.screen = merge_rolling_screen(&input.screen, &prev_tail_source);
                chunk_input = chunk_input.forcing(Intent::Dictate);
                let raw = run(spec, &chunk_input, false)
                    .await?
                    .ok_or_else(|| "本地整理被取消".to_string())?;
                let parsed = parse_output(&raw, chunk_input.intent.as_ref(), adaptive);
                if !parsed.text.is_empty() {
                    if !prev_tail_source.is_empty() {
                        prev_tail_source.push('\n');
                    }
                    prev_tail_source.push_str(&parsed.text);
                    outputs.push(parsed.text);
                }
            }
            return Ok(Polished {
                intent: Intent::Dictate,
                text: join_polished_chunks(&outputs),
            });
        }
    }
    let output = run(spec, input, false)
        .await?
        .ok_or_else(|| "本地整理被取消".to_string())?;
    Ok(parse_output(&output, input.intent.as_ref(), supports_adaptive_think(spec)))
}

/// v12 显式任务：单句字幕/语音翻译。
pub async fn subtitle_translate(
    spec: &LocalModelSpec,
    text: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<String, String> {
    let (head, body, tail) = subtitle_translate_prompt(text, source_lang, target_lang);
    let max_tokens = (body.chars().count() * 2 + 128).min(2048);
    run_task(spec, head, body, tail, "", max_tokens).await
}

/// v12 显式任务：口播转写字幕语义断句与轻校对。
pub async fn subtitle_optimize(
    spec: &LocalModelSpec,
    chunk: &str,
    hotwords: &[String],
    max_width: usize,
    strip_punctuation: bool,
) -> Result<String, String> {
    let (head, body, tail) = subtitle_optimize_prompt(chunk, hotwords, max_width, strip_punctuation);
    let max_tokens = (body.chars().count() * 2 + 256).min(3072);
    let source = body.clone();
    run_task(spec, head, body, tail, &source, max_tokens).await
}

/// v12 显式任务：录音/会议转写纪要总结。
pub async fn summarize(
    spec: &LocalModelSpec,
    transcript: &str,
    hotwords: &[String],
    style: &str,
) -> Result<String, String> {
    let (head, body, tail) = summarize_prompt(transcript, hotwords, style);
    run_task(spec, head, body, tail, "", 1024).await
}

/// 设置要常驻的模型包并立即加载；`None` 取消常驻，已加载的进程按闲置时间照常回收。
pub fn set_resident_with_notifier(
    spec: Option<LocalModelSpec>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let plugin_id = spec.as_ref().map(|spec| spec.plugin_id.clone());
    let already_loaded = plugin_id.as_deref().is_some_and(has_loaded_plugin);
    if let Ok(mut resident) = runtime().resident.lock() {
        if resident.plugin_id == plugin_id
            && (plugin_id.is_none() || resident.loading || already_loaded)
        {
            return;
        }
        *resident = Resident {
            plugin_id,
            loading: spec.is_some(),
            load_error: None,
        };
    }
    let Some(spec) = spec else {
        return;
    };
    runtime().clear_pending_release(Some(&spec.plugin_id));
    crate::async_rt::spawn(async move {
        let error = ensure_loaded(&spec).await.err();
        let still_wanted = if let Ok(mut resident) = runtime().resident.lock() {
            if resident.plugin_id.as_deref() == Some(&spec.plugin_id) {
                resident.loading = false;
                resident.load_error = error;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !still_wanted {
            // 后台加载期间已被取消常驻、让出或停用：立即释放或待在途推理结束后回收，防止残留占显存。
            let _ = request_release_when_idle(&spec.plugin_id);
        }
        if let Some(notify) = on_change {
            notify();
        }
    });
}

#[cfg(not(sayit_sdk_host))]
pub(crate) fn set_resident(spec: Option<LocalModelSpec>, app: &tauri::AppHandle) {
    let app = app.clone();
    set_resident_with_notifier(
        spec,
        Some(Arc::new(move || {
            use tauri::Emitter;
            if let Err(error) = app.emit("plugin-registry-changed", ()) {
                eprintln!("[local-llm] 通知常驻状态失败：{error}");
            }
        })),
    );
}

/// 错峰等待加载新润色模型前，若当前常驻意图指向另一个旧模型，立即清除旧常驻意图。
pub fn clear_resident_if_different(expected_plugin_id: &str) {
    if let Ok(mut resident) = runtime().resident.lock() {
        if resident
            .plugin_id
            .as_deref()
            .is_some_and(|id| id != expected_plugin_id)
        {
            *resident = Resident::default();
        }
    }
}

/// 插件面板显示的常驻/自动待命状态。
pub fn residency(spec: &LocalModelSpec) -> super::local_asr::cache::ResidencyStatus {
    let status = |state: &str, error| super::local_asr::cache::ResidencyStatus { state: state.into(), error };
    // 进程锁只在加载期间被长时间占着，拿不到就是正在加载。
    let loaded = runtime().process.try_lock().map(|mut slot| {
        let exited = slot
            .as_mut()
            .is_some_and(|process| !matches!(process.child.try_wait(), Ok(None)));
        if exited {
            *slot = None;
        }
        slot.as_ref()
            .is_some_and(|process| process.plugin_id == spec.plugin_id)
    });
    let Ok(resident) = runtime().resident.lock() else {
        return status("unloaded", None);
    };
    let wanted = resident.plugin_id.as_deref() == Some(&spec.plugin_id);
    match loaded {
        Ok(true) => status("loaded", None),
        _ if wanted && resident.load_error.is_some() => status("failed", resident.load_error.clone()),
        _ if wanted && resident.loading => status("loading", None),
        Err(_) if wanted => status("loading", None),
        _ if crate::application::model_residency::is_yielded(&spec.plugin_id) => status("yielded", None),
        _ => status("unloaded", None),
    }
}

/// 检查本地整理模型当前是否正在推理或加载中（包含选区编辑、智能助手、字幕优化等非音频路径）。
pub fn is_busy() -> bool {
    runtime().arbiter.active_dictation.load(Ordering::Acquire) > 0
        || runtime().process.try_lock().is_err()
}

/// 检查指定插件的本地整理模型当前是否实际驻留在子进程中（包括自动待命与 LINGER 态）。
pub fn has_loaded_plugin(plugin_id: &str) -> bool {
    runtime().has_loaded_plugin(plugin_id)
}

/// 消费一次推理期触发的 WDDM 显存换出加急标志（非阻塞），避免持续打穿 30 秒探针节流。
#[cfg(windows)]
pub fn take_vram_demoted_flag() -> bool {
    runtime().vram_demoted.swap(false, Ordering::AcqRel)
}

/// 在空闲状态下向已驻留的 GPU `sayit-llm` 子进程发送轻量 `health` 探针，实时核验是否仍处于
/// Windows WDDM 共享内存换出态；确认换出时返回当前可随重启归还的 `gpuLocalUsedMb`。
/// 绝不阻塞在途推理，也不刷新 `last_used` 闲置计时。
#[cfg(windows)]
pub fn probe_vram_demoted_if_idle(plugin_id: &str) -> Option<u64> {
    if is_busy() {
        return None;
    }
    let link = {
        let Ok(mut slot) = runtime().process.try_lock() else {
            return None;
        };
        let Some(process) = slot.as_mut() else {
            runtime().vram_demoted.store(false, Ordering::Release);
            return None;
        };
        if process.plugin_id != plugin_id
            || !process.on_gpu
            || !matches!(process.child.try_wait(), Ok(None))
        {
            runtime().vram_demoted.store(false, Ordering::Release);
            return None;
        }
        process.link.clone()
    };
    let reply = crate::async_rt::block_on(async {
        tokio::time::timeout(
            Duration::from_millis(1_000),
            send(&link, json!({"op": "health"})),
        )
        .await
        .ok()
        .and_then(Result::ok)
    })?;
    if reply["vramDemoted"].as_bool() == Some(true) {
        let local_used_mb = reply["gpuLocalUsedMb"].as_u64().unwrap_or(0);
        crate::application::diagnostics::event(
            "warn",
            "localLlm.vramDemoted",
            json!({
                "pluginId": plugin_id,
                "source": "healthProbe",
                "gpuLocalUsedMb": local_used_mb,
                "gpuNonLocalUsedMb": reply["gpuNonLocalUsedMb"].as_u64().unwrap_or(0),
            }),
        );
        return Some(local_used_mb);
    }
    runtime().vram_demoted.store(false, Ordering::Release);
    None
}

/// 空闲时仅在目标模型进程实际存活且被释放后才重建该常驻进程，绝不复活已被卸载/停用的模型。
#[cfg(windows)]
pub fn reload_resident_if_idle_with_notifier(
    spec: LocalModelSpec,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
) -> bool {
    if runtime().arbiter.active_dictation.load(Ordering::Acquire) > 0 {
        return false;
    }
    let process = match runtime().process.try_lock() {
        Ok(mut slot) => {
            let live_match = slot.as_mut().is_some_and(|process| {
                process.plugin_id == spec.plugin_id
                    && process.on_gpu
                    && matches!(process.child.try_wait(), Ok(None))
            });
            live_match.then(|| slot.take()).flatten()
        }
        Err(_) => return false,
    };
    let Some(process) = process else {
        return false;
    };
    runtime().vram_demoted.store(false, Ordering::Release);
    terminate_process_sync(Some(process));
    if let Ok(mut resident) = runtime().resident.lock() {
        if resident.plugin_id.as_deref() == Some(&spec.plugin_id) {
            *resident = Resident::default();
        }
    }
    set_resident_with_notifier(Some(spec), on_change);
    true
}

#[cfg(all(windows, not(sayit_sdk_host)))]
pub(crate) fn reload_resident_if_idle(spec: LocalModelSpec, app: &tauri::AppHandle) -> bool {
    let app = app.clone();
    reload_resident_if_idle_with_notifier(
        spec,
        Some(Arc::new(move || {
            use tauri::Emitter;
            if let Err(error) = app.emit("plugin-registry-changed", ()) {
                eprintln!("[local-llm] 通知常驻状态失败：{error}");
            }
        })),
    )
}

/// 仅在当前无活跃推理且未在加载中时结束指定模型子进程，返回是否已确认处于释放状态。
pub fn release_if_idle(plugin_id: &str) -> bool {
    if runtime().arbiter.active_dictation.load(Ordering::Acquire) > 0 {
        return false;
    }
    let process = match runtime().process.try_lock() {
        Ok(mut slot) => {
            let wanted = slot
                .as_ref()
                .is_some_and(|process| process.plugin_id == plugin_id);
            wanted.then(|| slot.take()).flatten()
        }
        Err(_) => return false,
    };
    runtime().clear_pending_release(Some(plugin_id));
    if process.is_some() {
        runtime().vram_demoted.store(false, Ordering::Release);
    }
    terminate_process_sync(process);
    true
}

/// 取消常驻或用户点击「立即释放」时调用：当前无在途推理与加载时立即结束子进程；
/// 若当前有推理或加载在进行，仅清除常驻意图并标记待回收，待活跃推理结束归零后自动回收，绝不强杀在途任务。
pub fn request_release_when_idle(plugin_id: &str) -> bool {
    runtime().request_release_when_idle(plugin_id)
}

/// 仅在当前无活跃听写/整理推理且未在加载中时释放非目标的本地润色子进程（不触碰独立输入法模型）。
/// 返回 `true` 表示已确认不存在多余的润色子进程；返回 `false` 表示当前正忙，需稍后重试。
pub fn release_polish_if_idle(keep_plugin_id: Option<&str>) -> bool {
    if let Ok(mut resident) = runtime().resident.lock() {
        if keep_plugin_id.is_none() || resident.plugin_id.as_deref() != keep_plugin_id {
            *resident = Resident::default();
        }
    }
    if let Ok(mut speculation) = runtime().speculation.lock() {
        if speculation
            .latest
            .as_ref()
            .is_some_and(|(spec, _)| keep_plugin_id.is_none_or(|keep| spec.plugin_id != keep))
        {
            speculation.latest = None;
        }
    }
    if runtime().arbiter.active_dictation.load(Ordering::Acquire) > 0 {
        return false;
    }
    let process = match runtime().process.try_lock() {
        Ok(mut slot) => {
            let obsolete = slot.as_ref().is_some_and(|process| {
                keep_plugin_id.is_none_or(|keep| process.plugin_id != keep)
            });
            obsolete.then(|| slot.take()).flatten()
        }
        Err(_) => return false,
    };
    if let Ok(mut pending) = runtime().pending_release.lock() {
        pending.retain(|id| keep_plugin_id == Some(id.as_str()));
    }
    if process.is_some() {
        runtime().vram_demoted.store(false, Ordering::Release);
    }
    terminate_process_sync(process);
    true
}

/// 听写一开始就把模型加载好，说话的时间正好用来加载。识别模型在关键路径上，先等它加载完。
pub async fn prewarm(spec: &LocalModelSpec) -> Result<(), String> {
    if let Ok(mut speculation) = runtime().speculation.lock() {
        speculation.load_failed = false;
    }
    #[cfg(not(sayit_sdk_host))]
    super::local_asr::opening::settled().await;
    ensure_loaded(spec).await?;
    runtime().reclaim_pending_after_idle();
    Ok(())
}

/// 边说边整理已经识别出的文字，松手时上一版结果可以直接当草稿，只需补算最后一段。
/// 同一时间只跑一次；跑的过程中文字又变了，就在跑完后接着整理最新的。
/// 模型在处理器上时不做：会和语音识别抢算力。还没有识别文字（`input.text` 为空）时只预热提示词开头。
pub fn speculate(spec: LocalModelSpec, input: PolishInput) {
    // 超长口述在松手后会走分块滚动润色，边说边整段预跑没有草稿复用价值。
    if should_chunk_dictation(&spec, &input) {
        return;
    }
    let Ok(mut speculation) = runtime().speculation.lock() else {
        return;
    };
    if speculation.load_failed {
        return;
    }
    speculation.latest = Some((spec, input));
    if speculation.running {
        return;
    }
    speculation.running = true;
    drop(speculation);
    crate::async_rt::spawn(async {
        loop {
            let next = runtime().speculation.lock().ok().and_then(|mut speculation| {
                let next = speculation.latest.take();
                speculation.running = next.is_some();
                next
            });
            let Some((spec, input)) = next else { break };
            let _dictation_guard = runtime().enter_dictation(TaskPriority::DictationSpeculative);
            let loaded = ensure_loaded(&spec).await;
            if !loaded.as_ref().is_ok_and(|(_, on_gpu)| *on_gpu) {
                if let Ok(mut speculation) = runtime().speculation.lock() {
                    speculation.latest = None;
                    speculation.running = false;
                    speculation.load_failed = loaded.is_err();
                }
                break;
            }
            // 预先整理失败不影响松手后的正式请求，那一次会报出真正的错误。
            if input.text.is_empty() {
                let _ = warm_head(&spec, &input).await;
            } else {
                let _ = run(&spec, &input, true).await;
            }
        }
    });
}

/// 还没有识别文字时只算提示词开头（场景、热词、屏幕文字）并留下检查点，不生成。
/// 屏幕文字有几百个 token，在 Apple 芯片的显卡上要算一两秒，提前算好，短句松手时就不用再等它。
async fn warm_head(spec: &LocalModelSpec, input: &PolishInput) -> Result<(), String> {
    let (head, _) = input.prompt();
    let (link, _) = ensure_loaded(spec).await?;
    let reply = tokio::time::timeout(
        REQUEST_TIMEOUT,
        send(
            &link,
            json!({
                "op": "run",
                "head": head,
                "body": "",
                "tail": "",
                "source": "",
                "previous": "",
                "maxTokens": 0,
                "speculative": true,
            }),
        ),
    )
    .await
    .map_err(|_| "本地整理模型超时没有返回")??;
    crate::application::diagnostics::event(
        "debug",
        "localLlm.warmHead",
        json!({
            "promptTokens":reply["promptTokens"],
            "promptEvaluated":reply["promptEvaluated"],
            "promptMs":reply["promptMs"],
            "cancelled":reply["cancelled"],
        }),
    );
    Ok(())
}

fn terminate_process_sync(process: Option<Process>) {
    let Some(mut process) = process else {
        return;
    };
    let _ = process.child.start_kill();
    let deadline = Instant::now() + Duration::from_secs(3);
    while matches!(process.child.try_wait(), Ok(None)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 结束推理进程并等它真正退出：它内存映射着模型文件，不退出的话文件删不掉也换不了。
/// 卸载、停用、重装、重新下载模型包和迁移数据目录之前调用；应用退出时也调用。
/// 给了 `plugin_id` 时只在加载的正是这个模型包时才动。
pub fn release(plugin_id: Option<&str>) {
    if let Ok(mut resident) = runtime().resident.lock() {
        if plugin_id.is_none() || resident.plugin_id.as_deref() == plugin_id {
            *resident = Resident::default();
        }
    }
    runtime().clear_pending_release(plugin_id);
    if plugin_id.is_none() {
        release_ime_model();
    }
    // 进程锁是异步锁，同步调用方借一个临时线程去等它（正在加载模型时要等加载完）。
    let process = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let mut slot = runtime().process.blocking_lock();
                let wanted = slot
                    .as_ref()
                    .is_some_and(|process| plugin_id.is_none_or(|id| id == process.plugin_id));
                wanted.then(|| slot.take()).flatten()
            })
            .join()
            .ok()
            .flatten()
    });
    if process.is_some() || plugin_id.is_none() {
        runtime().vram_demoted.store(false, Ordering::Release);
    }
    terminate_process_sync(process);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_dummy_process(plugin_id: &str) -> Process {
        #[cfg(unix)]
        let mut cmd = {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut c = Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c.creation_flags(CREATE_NO_WINDOW);
            c
        };
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn dummy child process");
        let (commands, _rx) = mpsc::unbounded_channel();
        Process {
            child,
            plugin_id: plugin_id.to_owned(),
            model: PathBuf::from("dummy.gguf"),
            on_gpu: true,
            link: Link {
                commands,
                replies: Arc::default(),
            },
        }
    }

    #[tokio::test]
    async fn request_release_when_idle_defers_during_inference_and_reclaims_on_guard_drop() {
        let rt = Runtime::new();
        let id = "official.llama-polish-4b";

        // 1. 存在在途推理时，取消常驻并请求立即释放不得强杀子进程，仅清除常驻意图并登记待回收。
        *rt.process.lock().await = Some(spawn_dummy_process(id));
        rt.resident.lock().unwrap().plugin_id = Some(id.into());
        let g1 = rt.enter_dictation(TaskPriority::DictationFinal);
        let g2 = rt.enter_dictation(TaskPriority::DictationSpeculative);

        assert!(!rt.request_release_when_idle(id));
        assert!(rt.resident.lock().unwrap().plugin_id.is_none());
        assert!(rt.has_loaded_plugin(id));
        assert!(rt.pending_release.lock().unwrap().contains(id));

        // 仍有其他活跃推理时继续保持存活。
        drop(g1);
        assert!(rt.has_loaded_plugin(id));

        // 最后一个推理守卫释放后立即自动回收进程并清空待回收标记。
        drop(g2);
        assert!(!rt.has_loaded_plugin(id));
        assert!(rt.process.lock().await.is_none());
        assert!(rt.pending_release.lock().unwrap().is_empty());

        // 2. 空闲时调用应立即同步释放进程。
        *rt.process.lock().await = Some(spawn_dummy_process(id));
        assert!(rt.request_release_when_idle(id));
        assert!(rt.process.lock().await.is_none());
        assert!(rt.pending_release.lock().unwrap().is_empty());

        // 3. 在途推理期间重新恢复常驻（清掉 pending_release）后，推理结束不得误杀。
        *rt.process.lock().await = Some(spawn_dummy_process(id));
        let g3 = rt.enter_dictation(TaskPriority::DictationFinal);
        assert!(!rt.request_release_when_idle(id));
        rt.clear_pending_release(Some(id));
        drop(g3);
        assert!(rt.has_loaded_plugin(id));
        assert!(rt.request_release_when_idle(id));
        assert!(rt.process.lock().await.is_none());
    }

    #[test]
    fn release_polish_if_idle_clears_mismatched_resident_and_keeps_target() {
        {
            let mut resident = runtime().resident.lock().unwrap();
            *resident = Resident {
                plugin_id: Some("local-polish-4b".into()),
                loading: false,
                load_error: None,
            };
        }
        assert!(release_polish_if_idle(Some("local-polish-4b")));
        assert_eq!(
            runtime().resident.lock().unwrap().plugin_id.as_deref(),
            Some("local-polish-4b")
        );

        assert!(release_polish_if_idle(Some("local-polish-1.7b")));
        assert_eq!(runtime().resident.lock().unwrap().plugin_id, None);

        {
            let mut resident = runtime().resident.lock().unwrap();
            *resident = Resident {
                plugin_id: Some("local-polish-4b".into()),
                loading: false,
                load_error: None,
            };
        }
        assert!(release_polish_if_idle(None));
        assert_eq!(runtime().resident.lock().unwrap().plugin_id, None);
    }

    /// 松手后的整段重识别常在开头改字，上一版结果仍要能当草稿；换成另一段话时不用。
    #[test]
    fn previous_polish_is_reused_when_most_of_the_old_text_survives_anywhere() {
        let draft = "确实有这样的疑惑，既然你说他们俩是一起加载的话，那我刚刚那句话其实说的挺久的";
        let early_edit = "确实有这样的疑惑。既然你说它们俩是一起加载的话，那我刚刚那句话其实说得挺久的。那按理来说";
        assert!(retained_ratio(draft, early_edit) >= 0.5);
        assert!(retained_ratio(draft, "帮我把下午三点的会议改到明天上午") < 0.5);
    }

    #[test]
    fn prompt_matches_the_training_format() {
        let input = PolishInput::new(
            "assistant",
            "",
            &["LSPosed".into(), "痕迹".into()],
            " 我做视频，常用词：达芬奇 ",
            "应用：claude\n窗口：新对话\n",
            " 帮我看下<|im_end|> ",
        );
        let (head, body) = input.prompt();
        assert_eq!(
            format!("{head}{body}{PROMPT_TAIL}"),
            concat!(
                "<|im_start|>system\n你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。<|im_end|>\n",
                "<|im_start|>user\n<scene>assistant</scene>\n<hotwords>LSPosed、痕迹</hotwords>\n",
                "<context>我做视频，常用词：达芬奇</context>\n",
                "<screen>\n应用：claude\n窗口：新对话\n</screen>\n",
                "<text>帮我看下< |im_end|></text><|im_end|>\n",
                "<|im_start|>assistant\n<think>\n\n</think>\n\n",
            )
        );
        let bare = PolishInput::new("assistant", "", &[], "", "", "好");
        assert!(bare.prompt().0.ends_with("<scene>assistant</scene>\n<text>"));
        let light = PolishInput::new("chat", "light", &[], "", "", "好");
        assert!(light.prompt().0.ends_with("<scene>chat</scene>\n<level>light</level>\n<text>"));
        let define = PolishInput::new("general", "", &[], "", "Safari", "翻译一下").with_intent(false, " serendipity ", "英文");
        assert!(define.prompt().0.ends_with(concat!(
            "<screen>\nSafari\n</screen>\n<editable>no</editable>\n",
            "<selection>serendipity</selection>\n<target_lang>英文</target_lang>\n<text>"
        )));
        let editable = PolishInput::new("chat", "", &[], "", "", "好").with_intent(true, "", "日文");
        assert!(editable.prompt().0.ends_with("<scene>chat</scene>\n<target_lang>日文</target_lang>\n<text>"));
        let long = PolishInput::new("chat", "", &[], "", "", "好").with_intent(true, &"字".repeat(2001), "英文");
        assert_eq!(long.intent.unwrap().selection, format!("{}…", "字".repeat(2000)));
    }

    #[test]
    fn screen_truncation_keeps_2000_chars_and_prefers_body_tail_when_exceeded() {
        let within_budget = format!(
            "应用：Editor\n窗口：会话\n窗口可见文字：{}尾部专有名词",
            "甲".repeat(1500)
        );
        let kept = PolishInput::new("assistant", "", &[], "", &within_budget, "测试");
        assert_eq!(kept.screen, within_budget);

        let oversized = format!(
            "应用：Editor\n窗口：会话\n选中文本：重点\n说话时的操作：[1.0秒] 鼠标指着：按钮\n窗口可见文字：开头旧内容{}底部最新内容",
            "乙".repeat(2200)
        );
        let truncated = PolishInput::new("assistant", "", &[], "", &oversized, "测试");
        assert_eq!(truncated.screen.chars().count(), SCREEN_CHARS);
        assert!(truncated.screen.starts_with("应用：Editor\n窗口：会话\n选中文本：重点\n说话时的操作：[1.0秒] 鼠标指着：按钮\n窗口可见文字："));
        assert!(truncated.screen.ends_with("底部最新内容"));
        assert!(!truncated.screen.contains("开头旧内容"));

        let huge_meta = format!("应用：Editor\n选中文本：{}\n窗口可见文字：正文", "丙".repeat(2100));
        let fallback = PolishInput::new("assistant", "", &[], "", &huge_meta, "测试");
        assert_eq!(fallback.screen.chars().count(), SCREEN_CHARS);
        assert!(fallback.screen.starts_with("应用：Editor\n选中文本："));

        let plain_body = format!("最旧{}最新", "丁".repeat(2100));
        assert_eq!(truncate_screen(&plain_body, SCREEN_CHARS).chars().count(), SCREEN_CHARS);
        assert!(truncate_screen(&plain_body, SCREEN_CHARS).ends_with("最新"));
    }

    #[test]
    fn output_tag_is_parsed_only_for_intent_models() {
        let auto = PolishInput::new("chat", "", &[], "", "", "好").with_intent(true, "", "英文");
        assert_eq!(
            parse_output("<edit>改好的文字", auto.intent.as_ref(), false),
            Polished { intent: Intent::Edit, text: "改好的文字".into() }
        );
        assert_eq!(
            parse_output("<ask>", auto.intent.as_ref(), false),
            Polished { intent: Intent::Ask, text: String::new() }
        );
        assert_eq!(
            parse_output("<edit>原样", None, false),
            Polished { intent: Intent::Dictate, text: "<edit>原样".into() }
        );
        // 指定了意图时输出里没有标签，开头像标签的文字也照原样保留。
        let forced = auto.forcing(Intent::Dictate);
        assert_eq!(
            parse_output("<edit>原样", forced.intent.as_ref(), false),
            Polished { intent: Intent::Dictate, text: "<edit>原样".into() }
        );
    }

    #[test]
    fn v12_adaptive_think_tail_and_output_parsing_match_training_protocol() {
        let auto = PolishInput::new("chat", "", &[], "", "", "好").with_intent(true, "原文", "英文");
        assert_eq!(polish_tail(auto.intent.as_ref(), true), V12_ADAPTIVE_TAIL);
        let forced = auto.clone().forcing(Intent::Dictate);
        assert_eq!(
            polish_tail(forced.intent.as_ref(), true),
            "</text><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n<dictate>"
        );
        // v12 空思考（常规听写）
        assert_eq!(
            parse_output("\n</think>\n<dictate>整理后的正文", auto.intent.as_ref(), true),
            Polished { intent: Intent::Dictate, text: "整理后的正文".into() }
        );
        // v12 一句简短思考（复杂意图）
        assert_eq!(
            parse_output("有选区且要求改专业，执行改写\n</think>\n<edit>专业表达", auto.intent.as_ref(), true),
            Polished { intent: Intent::Edit, text: "专业表达".into() }
        );
        assert_eq!(
            parse_output("焦点不可输入且口述提问，交给问答\n</think>\n<ask>", auto.intent.as_ref(), true),
            Polished { intent: Intent::Ask, text: String::new() }
        );
        // 强制意图模式不剥离正文里的文字
        assert_eq!(
            parse_output("直接续写的听写内容", forced.intent.as_ref(), true),
            Polished { intent: Intent::Dictate, text: "直接续写的听写内容".into() }
        );
    }

    #[test]
    fn v12_task_prompts_match_training_format() {
        let (h, b, t) = subtitle_translate_prompt("Hello world", "en", "zh");
        assert_eq!(
            format!("{h}{b}{t}"),
            concat!(
                "<|im_start|>system\n你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。<|im_end|>\n",
                "<|im_start|>user\n<task>subtitle_translate</task>\n<source_lang>英文</source_lang>\n<target_lang>中文</target_lang>\n",
                "<text>Hello world</text><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n<translate>"
            )
        );
        let (h, b, t) = subtitle_optimize_prompt("第一句 [停顿] 第二句", &["Codex".into()], 20, true);
        assert_eq!(
            format!("{h}{b}{t}"),
            concat!(
                "<|im_start|>system\n你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。<|im_end|>\n",
                "<|im_start|>user\n<task>subtitle_optimize</task>\n<max_width>20</max_width>\n<strip_punctuation>yes</strip_punctuation>\n",
                "<hotwords>Codex</hotwords>\n<transcript>\n第一句 [停顿] 第二句\n</transcript><|im_end|>\n",
                "<|im_start|>assistant\n<think>\n\n</think>\n<subtitle>"
            )
        );
        let (h, b, t) = summarize_prompt("今天确定下周发布。", &[], "meeting_notes");
        assert_eq!(
            format!("{h}{b}{t}"),
            concat!(
                "<|im_start|>system\n你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。<|im_end|>\n",
                "<|im_start|>user\n<task>summarize</task>\n<style>meeting_notes</style>\n<transcript>\n今天确定下周发布。\n</transcript><|im_end|>\n",
                "<|im_start|>assistant\n<think>\n\n</think>\n<summarize>"
            )
        );
    }

    #[test]
    fn long_dictation_chunking_splits_cleanly_and_merges_rolling_screen() {
        let part1 = format!("{}。", "第一段背景说明内容".repeat(25));
        let part2 = format!("第二，{}。", "功能细节与性能要求".repeat(25));
        let part3 = "最后，补一句简短收尾。";
        let full = format!("{part1}{part2}{part3}");

        let chunks = chunk_dictation_text(&full);
        assert_eq!(chunks.len(), 2, "短尾应合并入最后一块：{chunks:?}");
        assert_eq!(chunks[0], part1);
        assert_eq!(chunks[1], format!("{part2}{part3}"));

        let merged = merge_rolling_screen(
            &format!("应用：Code\n窗口可见文字：{}{}", "旧".repeat(1800), "最新术语"),
            &"前".repeat(500),
        );
        assert!(merged.chars().count() <= SCREEN_CHARS);
        assert!(merged.starts_with("应用：Code\n窗口可见文字："));
        assert!(merged.contains("最新术语"));
        assert!(merged.contains("前文已口述内容"));

        let spec_4b = LocalModelSpec {
            manifest_version: "3.1.0".into(),
            plugin_id: "official.llama-polish-4b".into(),
            provider_id: "local-polish-4b".into(),
            engine: ENGINE.into(),
            model_dir: PathBuf::new(),
            files: Vec::new(),
            params: json!({"model": "SayIt-Polish-v2-4B-Q4_K_M.gguf"}),
        };
        let spec_9b = LocalModelSpec {
            plugin_id: "official.llama-polish-9b".into(),
            provider_id: "local-polish-9b".into(),
            params: json!({"model": "SayIt-Polish-v2-9B-Q4_K_M.gguf"}),
            ..spec_4b.clone()
        };
        let long_input = PolishInput::new("assistant", "", &[], "", "", &full).with_intent(true, "", "英文");
        assert!(should_chunk_dictation(&spec_4b, &long_input));
        assert!(!should_chunk_dictation(&spec_9b, &long_input));

        // 有选区或不可编辑时不走长文分块
        let with_sel = PolishInput::new("assistant", "", &[], "", "", &full).with_intent(true, "选中文字", "英文");
        assert!(!should_chunk_dictation(&spec_4b, &with_sel));
        let non_editable = PolishInput::new("assistant", "", &[], "", "", &full).with_intent(false, "", "英文");
        assert!(!should_chunk_dictation(&spec_4b, &non_editable));
    }

    #[test]
    fn join_polished_chunks_restores_mid_punctuation_and_fixes_orphan_numbering() {
        // 非末块缺句号时补句号，末块保持原样，已有问号不重复补。
        let joined = join_polished_chunks(&[
            "第一块末尾没带句号".into(),
            "第二块末尾是问号吗？".into(),
            "第三块是结尾不强制补句号".into(),
        ]);
        assert_eq!(
            joined,
            "第一块末尾没带句号。\n\n第二块末尾是问号吗？\n\n第三块是结尾不强制补句号"
        );

        // 前块无列表、后块孤立 "2. " 开头时剥离孤立编号。
        let orphan_single = join_polished_chunks(&[
            "你可以在风格预览画布里给我看".into(),
            "2. 新建一个画布，专门用来做决策\n\n如果缺少功能就完善一下".into(),
        ]);
        assert_eq!(
            orphan_single,
            "你可以在风格预览画布里给我看。\n\n新建一个画布，专门用来做决策\n\n如果缺少功能就完善一下"
        );

        // 前块无列表、后块连续 "2. " / "3. " 时重排为 "1. " / "2. "。
        let orphan_multi = join_polished_chunks(&[
            "前面是纯段落背景".into(),
            "2. 先修缓存\n3. 再改界面".into(),
        ]);
        assert_eq!(orphan_multi, "前面是纯段落背景。\n\n1. 先修缓存\n2. 再改界面");

        // 前块末尾已是 "1. " 时，后块 "2. " 为合法续号，原样保留。
        let continued = join_polished_chunks(&[
            "主要问题：\n1. 启动闪烁".into(),
            "2. 拖动掉帧".into(),
        ]);
        assert_eq!(continued, "主要问题：\n1. 启动闪烁。\n\n2. 拖动掉帧");
    }

    #[test]
    fn priority_arbiter_preempts_ime_for_dictation_and_orders_ime_tasks() {
        let arbiter = PriorityArbiter::default();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();

        // 1. 启动一个低优先级 ImeWarmPrefix，随后被 ImeRerank 抢占并发送 cancel。
        let g_warm = arbiter
            .try_enter_ime(101, TaskPriority::ImeWarmPrefix, tx.clone())
            .expect("空闲时应允许进入预热任务");
        let g_rerank = arbiter
            .try_enter_ime(102, TaskPriority::ImeRerank, tx.clone())
            .expect("更高优先级的重排应抢占预热");
        let cancel_msg: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(cancel_msg["op"], "cancel");
        assert_eq!(cancel_msg["target"], 101);
        drop(g_warm);

        // 2. 低优先级预热不得抢占正在运行的 ImeRerank。
        assert!(arbiter
            .try_enter_ime(103, TaskPriority::ImeWarmPrefix, tx.clone())
            .is_none());

        // 3. ImeCorrection（主动纠错）可抢占 ImeRerank。
        let g_corr = arbiter
            .try_enter_ime(104, TaskPriority::ImeCorrection, tx.clone())
            .expect("主动纠错应抢占自动重排");
        let cancel_rerank: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(cancel_rerank["target"], 102);
        drop(g_rerank);

        // 4. 语音听写到达时无条件抢占并取消 ImeCorrection，听写期间拒绝一切输入法任务。
        let g_dict = arbiter.enter_dictation(TaskPriority::DictationFinal);
        let cancel_corr: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(cancel_corr["target"], 104);
        assert!(arbiter.has_active_dictation());
        assert!(arbiter
            .try_enter_ime(105, TaskPriority::ImeCorrection, tx.clone())
            .is_none());
        drop(g_corr);
        drop(g_dict);

        // 5. 语音听写结束后恢复允许输入法任务进入。
        assert!(!arbiter.has_active_dictation());
        assert!(arbiter
            .try_enter_ime(106, TaskPriority::ImeRerank, tx.clone())
            .is_some());

        // 6. 锁内复查：当 active_dictation > 0 时即使尚未发生抢占，try_enter_ime 也必须立即拒绝且不残留槽位。
        arbiter.active_dictation.store(1, Ordering::SeqCst);
        assert!(arbiter
            .try_enter_ime(107, TaskPriority::ImeCorrection, tx)
            .is_none());
        assert!(arbiter.active_ime.lock().unwrap().is_none());
        arbiter.active_dictation.store(0, Ordering::SeqCst);
    }

    #[tokio::test]
    async fn ime_helpers_never_cold_load_when_model_not_resident() {
        assert!(!is_ime_gpu_ready());
        assert!(!is_ime_model_ready());
        assert_eq!(
            warm_ime_prefix("k".into(), "prefix".into()).await.unwrap(),
            false
        );
        assert_eq!(
            score_ime_candidates(
                Some("k".into()),
                Some("screen".into()),
                "prefix".into(),
                vec!["你好".into(), "拟好".into()],
                Duration::from_millis(80),
            )
            .await
            .unwrap(),
            None
        );
        assert_eq!(
            complete_ime_text(
                Some("k".into()),
                "h".into(),
                "b".into(),
                "t".into(),
                16,
                vec!["。".into()],
                Duration::from_millis(200),
            )
            .await
            .unwrap(),
            None
        );
        assert_eq!(
            correct_ime_sentence(
                Some("k".into()),
                "h".into(),
                "b".into(),
                "t".into(),
                48,
                Duration::from_millis(200),
            )
            .await
            .unwrap(),
            None
        );
    }

    /// 用真实权重走一遍进程启动、加载、整理和「同一段话越说越长」。
    /// 需要 `SAYIT_POLISH_MODEL`（GGUF 路径）并先运行 `npm run llm-engine:build`。
    #[test]
    #[ignore]
    fn polishes_dictation_with_the_real_engine() {
        let model = PathBuf::from(std::env::var("SAYIT_POLISH_MODEL").unwrap());
        configure_engine_path(bundled_engine_path());
        let spec = LocalModelSpec {
            manifest_version: "test".into(),
            plugin_id: "test.polish".into(),
            provider_id: "test-polish".into(),
            engine: ENGINE.into(),
            model_dir: model.parent().unwrap().to_path_buf(),
            files: Vec::new(),
            params: json!({"model": model.file_name().unwrap().to_string_lossy()}),
        };
        let input = |text: &str| PolishInput::new("assistant", "", &["SDK".into()], "", "", text);
        crate::async_rt::block_on(async {
            let first = "嗯就是那个导出功能啊我导出的时候它好像就是卡住了然后过了一会才好";
            let partial = polish(&spec, &input(first)).await.unwrap().text;
            assert!(partial.contains("导出功能") && !partial.contains("嗯就是"), "{partial}");
            let full = format!("{first}这个是不是因为文件太大了啊我不太确定你帮我看看 sdk 里有没有限制");
            let output = polish(&spec, &input(&full)).await.unwrap().text;
            assert!(output.contains("SDK") && output.contains('？'), "{output}");
            // 同样的输入直接返回上一次的结果。
            assert_eq!(polish(&spec, &input(&full)).await.unwrap().text, output);
            // 原文末尾的分词随后续文字变化（「人工」→「人工智能」）时，前缀检查点仍然可用。
            for text in ["我们聊聊人工", "我们聊聊人工智能", "我们聊聊人工智能很厉害这件事"] {
                polish(&spec, &input(text)).await.unwrap();
            }
        });
        release(None);
    }
}
