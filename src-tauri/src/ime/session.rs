use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use sayit_overlay_core::ime_candidate::AiHintState;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::ime::ai_correction::{
    can_trigger_correction, inject_correction_candidate, CorrectionInput,
};
use crate::ime::ai_rerank::RerankResult;
use crate::ime::protocol::{
    CandidatePayload, CandidateSource, ClientRequest, FocusInPayload, FocusOutPayload,
    ImeConfigPayload, ImeStatusPayload, InputRect, KeyEventPayload, KeyResponseData, ServerPush,
    ServerResponse, StartSessionPayload, UpdateInputPosPayload, ERR_IME_DISABLED, ERR_INTERNAL,
    ERR_INVALID_FRAME, ERR_PROTECTED_FIELD, ERR_SESSION_NOT_FOUND, ERR_UNKNOWN_OP,
    ERR_UNSUPPORTED_VERSION, PROTOCOL_VERSION,
};
use crate::state::ImeSettings;

pub(super) const IBUS_SPACE: u32 = 0x0020;
pub(super) const IBUS_MINUS: u32 = 0x002D;
pub(super) const IBUS_EQUAL: u32 = 0x003D;
pub(super) const IBUS_BACKSPACE: u32 = 0xFF08;
const IBUS_TAB: u32 = 0xFF09;
pub(super) const IBUS_RETURN: u32 = 0xFF0D;
pub(super) const IBUS_KP_ENTER: u32 = 0xFF8D;
pub(super) const IBUS_ESCAPE: u32 = 0xFF1B;
pub(super) const IBUS_LEFT: u32 = 0xFF51;
pub(super) const IBUS_UP: u32 = 0xFF52;
pub(super) const IBUS_RIGHT: u32 = 0xFF53;
pub(super) const IBUS_DOWN: u32 = 0xFF54;
pub(super) const IBUS_PAGE_UP: u32 = 0xFF55;
pub(super) const IBUS_PAGE_DOWN: u32 = 0xFF56;
pub(super) const IBUS_SHIFT_L: u32 = 0xFFE1;
pub(super) const IBUS_SHIFT_R: u32 = 0xFFE2;

const IBUS_SHIFT_MASK: u32 = 1 << 0;
pub(super) const IBUS_CONTROL_MASK: u32 = 1 << 2;
pub(super) const IBUS_ALT_MASK: u32 = 1 << 3;
pub(super) const IBUS_SUPER_MASK: u32 = 1 << 10;
pub(super) const IBUS_RELEASE_MASK: u32 = 1 << 14;
pub(super) const RIME_RELEASE_MASK: u32 = 1 << 30;

const DEFAULT_STALE_SESSION_MS: u64 = 30 * 60 * 1000;
const RECENT_COMMIT_MAX_CHARS: usize = 80;
const RECENT_COMMIT_TTL_MS: u64 = 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 平台无关的单个输入法会话状态快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImeSessionState {
    pub(crate) session_id: u64,
    pub(crate) app_name: String,
    pub(crate) pid: u32,
    pub(crate) tid: u32,
    pub(crate) hwnd: u64,
    pub(crate) arch: String,
    pub(crate) caret_rect: Option<InputRect>,
    pub(crate) is_immersive: bool,
    pub(crate) is_password: bool,
    pub(crate) is_readonly: bool,
    pub(crate) ascii_mode: bool,
    pub(crate) full_shape: bool,
    pub(crate) composing: bool,
    pub(crate) preedit: String,
    pub(crate) last_active_ms: u64,
}

impl ImeSessionState {
    pub(crate) fn is_protected(&self) -> bool {
        self.is_password || self.is_readonly
    }
}

/// 平台无关的输入法核心引擎接口。
pub(crate) trait ImeEngine: Send + Sync {
    fn schema_id(&self) -> String;
    fn schema_name(&self) -> String;

    fn process_key(
        &self,
        session: &mut ImeSessionState,
        key: KeyEventPayload,
        shift_toggle_en: bool,
        _context: &str,
    ) -> KeyResponseData;

    fn commit_composition(&self, session: &mut ImeSessionState) -> KeyResponseData;
    fn clear_composition(&self, session: &mut ImeSessionState) -> KeyResponseData;
    fn select_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData;
    fn highlight_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData;
    fn change_page(&self, session: &mut ImeSessionState, backward: bool) -> KeyResponseData;

    /// 将前端/协议层的模式开关同步回底层引擎（如中英文或全半角切换）。
    fn sync_mode(&self, _session: &mut ImeSessionState) {}

    /// 会话关闭、过期清理或被替换时释放该会话在引擎内持有的辅助状态。
    fn on_session_removed(&self, _session_id: u64) {}
}

/// 驱动原生候选条的轻量状态通知事件（在会话锁外异步投递，绝不阻塞按键 IPC 返回）。
#[derive(Clone, Debug)]
pub(crate) enum CandidateUiUpdate {
    Sync {
        response: KeyResponseData,
        caret: Option<InputRect>,
        ai_hint: AiHintState,
    },
    MoveCaret(InputRect),
    Hide,
}

pub(crate) type CandidateUiObserver = Arc<dyn Fn(CandidateUiUpdate) + Send + Sync>;

/// 会话级生命周期与按键活动事件（锁外异步派发给屏幕上下文与 AI 调度器）。
#[derive(Clone, Debug)]
pub(crate) enum SessionEvent {
    FocusIn(ImeSessionState),
    FocusOut(u64),
    SessionRemoved(u64),
    KeyActivity {
        session: ImeSessionState,
        key_revision: u64,
        response: KeyResponseData,
        recent_committed: String,
        /// 用户正在使用方向键/翻页键挑选候选时为真：取消在途 AI 重排且不再触发新一轮重排，避免高亮闪回首位。
        suppress_rerank: bool,
    },
    CorrectionRequested {
        session: ImeSessionState,
        key_revision: u64,
        input: CorrectionInput,
    },
}

pub(crate) type SessionEventObserver = Arc<dyn Fn(SessionEvent) + Send + Sync>;

/// 平台无关的语音原生流式上屏桥接契约：所有推送/提交/取消均绑定目标 `session_id`，
/// 绝不盲发给任意当前聚焦会话。
pub(crate) trait ImeCommitBridge: Send + Sync {
    fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64>;
    fn is_ime_session_active_for_foreground(
        &self,
        session_id: u64,
        foreground_hwnd: Option<u64>,
    ) -> bool;
    fn push_voice_composition(&self, session_id: u64, text: &str, cursor: i32) -> Result<(), String>;
    fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String>;
    fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String>;
}

/// 内置调试回环引擎：脱离外部词库独立验证 TSF 与主进程全链路通信。
#[derive(Default)]
pub(crate) struct LoopbackEngine {
    shift_tap_armed: Mutex<HashMap<u64, bool>>,
    highlighted: Mutex<HashMap<u64, usize>>,
}

impl LoopbackEngine {
    fn build_candidates(&self, preedit: &str) -> Vec<CandidatePayload> {
        if preedit.is_empty() {
            return Vec::new();
        }
        vec![
            CandidatePayload {
                text: preedit.to_string(),
                comment: "回环原文".to_string(),
                label: "1".to_string(),
                source: CandidateSource::Normal,
            },
            CandidatePayload {
                text: format!("[说吧]{preedit}"),
                comment: "联调验证".to_string(),
                label: "2".to_string(),
                source: CandidateSource::Normal,
            },
        ]
    }

    fn status_for(&self, session: &ImeSessionState) -> ImeStatusPayload {
        ImeStatusPayload {
            ascii_mode: session.ascii_mode,
            composing: session.composing,
            disabled: false,
            full_shape: session.full_shape,
            schema_id: self.schema_id(),
            schema_name: self.schema_name(),
        }
    }

    fn snapshot_response(
        &self,
        session: &ImeSessionState,
        eaten: bool,
        commit: String,
    ) -> KeyResponseData {
        let candidates = self.build_candidates(&session.preedit);
        let hi = self
            .highlighted
            .lock()
            .ok()
            .and_then(|map| map.get(&session.session_id).copied())
            .unwrap_or(0)
            .min(candidates.len().saturating_sub(1));
        KeyResponseData {
            eaten,
            commit,
            preedit: session.preedit.clone(),
            cursor: session.preedit.chars().count() as i32,
            composing: session.composing,
            status: self.status_for(session),
            config: ImeConfigPayload::default(),
            candidates,
            highlighted: hi,
            page: 0,
            is_last_page: true,
        }
    }
}

impl ImeEngine for LoopbackEngine {
    fn schema_id(&self) -> String {
        "sayit_loopback".to_string()
    }

    fn schema_name(&self) -> String {
        "说吧输入法（联调回环）".to_string()
    }

    fn on_session_removed(&self, session_id: u64) {
        if let Ok(mut armed) = self.shift_tap_armed.lock() {
            armed.remove(&session_id);
        }
        if let Ok(mut hi) = self.highlighted.lock() {
            hi.remove(&session_id);
        }
    }

    fn process_key(
        &self,
        session: &mut ImeSessionState,
        key: KeyEventPayload,
        shift_toggle_en: bool,
        _context: &str,
    ) -> KeyResponseData {
        let is_release = key.is_key_up || (key.mask & IBUS_RELEASE_MASK) != 0;
        let is_shift_key = key.keycode == IBUS_SHIFT_L || key.keycode == IBUS_SHIFT_R;

        if shift_toggle_en && is_shift_key {
            if let Ok(mut armed) = self.shift_tap_armed.lock() {
                if !is_release {
                    armed.insert(session.session_id, true);
                    return self.snapshot_response(session, false, String::new());
                } else if armed.remove(&session.session_id).unwrap_or(false) {
                    session.ascii_mode = !session.ascii_mode;
                    let commit = if session.ascii_mode && session.composing {
                        session.composing = false;
                        std::mem::take(&mut session.preedit)
                    } else {
                        String::new()
                    };
                    return self.snapshot_response(session, !commit.is_empty(), commit);
                }
            }
            return self.snapshot_response(session, false, String::new());
        }

        if let Ok(mut armed) = self.shift_tap_armed.lock() {
            armed.insert(session.session_id, false);
        }

        if is_release || session.ascii_mode {
            return self.snapshot_response(session, false, String::new());
        }

        let has_cmd_mod =
            (key.mask & (IBUS_CONTROL_MASK | IBUS_ALT_MASK | IBUS_SUPER_MASK)) != 0;
        if has_cmd_mod {
            return self.snapshot_response(session, false, String::new());
        }

        match key.keycode {
            code @ 0x61..=0x7A if (key.mask & IBUS_SHIFT_MASK) == 0 => {
                session.preedit.push(code as u8 as char);
                session.composing = true;
                if let Ok(mut map) = self.highlighted.lock() {
                    map.insert(session.session_id, 0);
                }
                self.snapshot_response(session, true, String::new())
            }
            IBUS_BACKSPACE if session.composing => {
                session.preedit.pop();
                session.composing = !session.preedit.is_empty();
                self.snapshot_response(session, true, String::new())
            }
            IBUS_ESCAPE if session.composing => {
                session.preedit.clear();
                session.composing = false;
                self.snapshot_response(session, true, String::new())
            }
            IBUS_SPACE if session.composing => {
                let candidates = self.build_candidates(&session.preedit);
                let hi = self
                    .highlighted
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&session.session_id).copied())
                    .unwrap_or(0);
                let commit = candidates
                    .get(hi)
                    .map(|c| c.text.clone())
                    .unwrap_or_else(|| session.preedit.clone());
                session.preedit.clear();
                session.composing = false;
                self.snapshot_response(session, true, commit)
            }
            IBUS_RETURN | IBUS_KP_ENTER if session.composing => {
                let commit = std::mem::take(&mut session.preedit);
                session.composing = false;
                self.snapshot_response(session, true, commit)
            }
            code @ 0x31..=0x39 if session.composing => {
                let idx = (code - 0x31) as usize;
                self.select_candidate(session, idx)
            }
            _ => self.snapshot_response(session, false, String::new()),
        }
    }

    fn commit_composition(&self, session: &mut ImeSessionState) -> KeyResponseData {
        let commit = std::mem::take(&mut session.preedit);
        session.composing = false;
        self.snapshot_response(session, !commit.is_empty(), commit)
    }

    fn clear_composition(&self, session: &mut ImeSessionState) -> KeyResponseData {
        let had = !session.preedit.is_empty() || session.composing;
        session.preedit.clear();
        session.composing = false;
        self.snapshot_response(session, had, String::new())
    }

    fn select_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData {
        if !session.composing {
            return self.snapshot_response(session, false, String::new());
        }
        let candidates = self.build_candidates(&session.preedit);
        let Some(chosen) = candidates.get(index) else {
            return self.snapshot_response(session, false, String::new());
        };
        let commit = chosen.text.clone();
        session.preedit.clear();
        session.composing = false;
        self.snapshot_response(session, true, commit)
    }

    fn highlight_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData {
        if !session.composing {
            return self.snapshot_response(session, false, String::new());
        }
        let candidates = self.build_candidates(&session.preedit);
        if index < candidates.len() {
            if let Ok(mut map) = self.highlighted.lock() {
                map.insert(session.session_id, index);
            }
            return self.snapshot_response(session, true, String::new());
        }
        self.snapshot_response(session, false, String::new())
    }

    fn change_page(&self, session: &mut ImeSessionState, _backward: bool) -> KeyResponseData {
        self.snapshot_response(session, false, String::new())
    }
}

/// AI 重排/纠错/快捷短语覆盖层中每个展示位对应的真实选词动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidateOverrideTarget {
    /// 指向底层引擎当前页的原始候选索引：选中时委托 `engine.select_candidate(idx)`，
    /// 保留长句剩余拼音并触发水杉用户词频学习。
    EngineIndex(usize),
    /// 仅用于 AI 纠错生成的整句替换结果：选中时清空组合串并提交合成文本。
    CommitSynthesized(String),
    /// 快捷短语候选：选中时清空组合串并实时渲染动态变量后提交完整正文。
    CommitSnippet(String),
}

/// 供输入法实时匹配的内存快捷短语索引条目（由应用设置同步写入，不落盘）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImeSnippetEntry {
    pub(crate) trigger: String,
    pub(crate) shortcut_code: String,
    pub(crate) trigger_pinyins: Vec<String>,
    pub(crate) trigger_initials: Vec<String>,
    pub(crate) content: String,
}

const MAX_IME_SNIPPET_CANDIDATES: usize = 3;
const MAX_IME_SNIPPET_PREVIEW_CHARS: usize = 22;

fn snippet_preview_text(content: &str) -> String {
    let single_line: String = content
        .chars()
        .map(|ch| if ch == '\r' || ch == '\n' || ch == '\t' { ' ' } else { ch })
        .collect();
    let compact = single_line.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = compact.chars().collect();
    if chars.len() <= MAX_IME_SNIPPET_PREVIEW_CHARS {
        compact
    } else {
        let mut out: String = chars[..MAX_IME_SNIPPET_PREVIEW_CHARS].iter().collect();
        out.push('…');
        out
    }
}

fn normalize_ime_code(preedit: &str) -> String {
    preedit
        .chars()
        .filter(|ch| ch.is_ascii_alphabetic())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// 按当前组合编码为首页候选注入匹配的快捷短语。
/// - 若组合串中已包含非 ASCII 汉字（部分已选词的长句组合），跳过注入以免清空前段已选汉字；
/// - 自定义打字短码完全相等：置顶第 1 位（可直接按空格秒出）；
/// - 触发词全拼/简拼完全匹配或 ≥2 字符短码前缀匹配：插在第 2 位，不抢占常规打字首候选。
fn apply_snippet_candidates_to_response(
    response: &mut KeyResponseData,
    snippets: &[ImeSnippetEntry],
) -> Option<Vec<CandidateOverrideTarget>> {
    if !response.composing || response.page != 0 || snippets.is_empty() {
        return None;
    }
    if response.preedit.chars().any(|ch| !ch.is_ascii()) {
        return None;
    }
    let code = normalize_ime_code(&response.preedit);
    if code.is_empty() {
        return None;
    }

    let mut exact_code_hits: Vec<&ImeSnippetEntry> = Vec::new();
    let mut secondary_hits: Vec<&ImeSnippetEntry> = Vec::new();
    for entry in snippets {
        if entry.content.is_empty() {
            continue;
        }
        if !entry.shortcut_code.is_empty() && entry.shortcut_code == code {
            exact_code_hits.push(entry);
            continue;
        }
        let code_prefix = code.len() >= 2
            && !entry.shortcut_code.is_empty()
            && entry.shortcut_code.starts_with(&code);
        let pinyin_hit = code.len() >= 2
            && (entry.trigger_pinyins.iter().any(|py| py == &code)
                || entry.trigger_initials.iter().any(|init| init == &code));
        if code_prefix || pinyin_hit {
            secondary_hits.push(entry);
        }
    }

    if exact_code_hits.is_empty() && secondary_hits.is_empty() {
        return None;
    }

    let orig_candidates = std::mem::take(&mut response.candidates);
    // 水杉已按页切好候选，不能在这里丢弃页尾。额外短语只用剩余数字键，第十项用 0。
    let snippet_slots = (exact_code_hits.len() + secondary_hits.len())
        .min(MAX_IME_SNIPPET_CANDIDATES)
        .min(10usize.saturating_sub(orig_candidates.len()));
    let cap = orig_candidates.len() + snippet_slots;
    let mut merged: Vec<CandidatePayload> = Vec::with_capacity(cap);
    let mut targets: Vec<CandidateOverrideTarget> = Vec::with_capacity(cap);
    let mut inserted = 0usize;

    let make_candidate = |entry: &ImeSnippetEntry| CandidatePayload {
        text: snippet_preview_text(&entry.content),
        comment: if entry.trigger.is_empty() {
            "短语".to_string()
        } else {
            format!("短语·{}", entry.trigger)
        },
        label: String::new(),
        source: CandidateSource::Normal,
    };

    // 1. 精确短码命中放首位（高亮第 1 项）
    let has_exact_top = !exact_code_hits.is_empty();
    for entry in exact_code_hits {
        if inserted >= snippet_slots {
            break;
        }
        merged.push(make_candidate(entry));
        targets.push(CandidateOverrideTarget::CommitSnippet(entry.content.clone()));
        inserted += 1;
    }

    let mut orig_iter = orig_candidates.into_iter().enumerate();
    // 2. 若无精确短码置顶，保留原第 1 位日常打字候选不被抢占
    if !has_exact_top {
        if let Some((orig_idx, first)) = orig_iter.next() {
            merged.push(first);
            targets.push(CandidateOverrideTarget::EngineIndex(orig_idx));
        }
    }

    // 3. 次级命中（短码前缀 / 触发词全拼与简拼）紧随第 1 位之后
    for entry in secondary_hits {
        if inserted >= snippet_slots {
            break;
        }
        merged.push(make_candidate(entry));
        targets.push(CandidateOverrideTarget::CommitSnippet(entry.content.clone()));
        inserted += 1;
    }

    // 4. 补齐剩余原有候选
    for (orig_idx, cand) in orig_iter {
        merged.push(cand);
        targets.push(CandidateOverrideTarget::EngineIndex(orig_idx));
    }

    for (idx, cand) in merged.iter_mut().enumerate() {
        cand.label = ((idx + 1) % 10).to_string();
    }
    response.candidates = merged;
    response.highlighted = 0;
    Some(targets)
}

struct ActiveSession {
    state: ImeSessionState,
    push_tx: mpsc::Sender<ServerPush>,
    /// 单调递增的版本号：每次按键、选词、翻页、切焦或模式变更递增，用于丢弃过期 AI 回调。
    key_revision: u64,
    /// 最近已上屏的纯内存前文缓存（切窗/密码框/超时自动清空，绝不落盘）。
    recent_committed: String,
    recent_committed_at_ms: u64,
    /// TSF 直接读取到的输入框光标前真实上文（非密码框），优先于内存拼接缓存使用。
    surrounding_before: String,
    surrounding_before_at_ms: u64,
    /// 最近一次组合态响应快照，供异步 AI 重排与纠错回填使用。
    last_response: Option<KeyResponseData>,
    /// 当 AI 重排或纠错调整了第 0 页展示候选顺序时，保存与展示位一一对应的选词目标。
    ai_candidates_override: Option<Vec<CandidateOverrideTarget>>,
    ai_highlighted: usize,
    /// 当前正在展示的句末灰字续写文本；仅在此字段为 `Some` 且无修饰键按 `Tab` 时才采纳。
    active_completion: Option<String>,
}

fn sanitize_surrounding_before(raw: &str) -> String {
    // 仅保留光标所在当前行尾部最多 60 字，并剔除 U+FFFC（图片等嵌入式占位符）与控制字符。
    let last_line = raw
        .rsplit(|c| c == '\n' || c == '\r')
        .next()
        .unwrap_or(raw);
    let cleaned: String = last_line
        .chars()
        .filter(|&c| c != '\u{FFFC}' && (!c.is_control() || c == ' '))
        .collect();
    let trimmed = cleaned.trim_start();
    let count = trimmed.chars().count();
    if count > 60 {
        trimmed.chars().skip(count - 60).collect()
    } else {
        trimmed.to_string()
    }
}

impl ActiveSession {
    fn new(state: ImeSessionState, push_tx: mpsc::Sender<ServerPush>) -> Self {
        Self {
            state,
            push_tx,
            key_revision: 0,
            recent_committed: String::new(),
            recent_committed_at_ms: 0,
            surrounding_before: String::new(),
            surrounding_before_at_ms: 0,
            last_response: None,
            ai_candidates_override: None,
            ai_highlighted: 0,
            active_completion: None,
        }
    }

    fn bump_revision(&mut self) -> u64 {
        self.key_revision = self.key_revision.wrapping_add(1);
        self.key_revision
    }

    fn clear_ai_transient(&mut self) {
        self.ai_candidates_override = None;
        self.ai_highlighted = 0;
        self.active_completion = None;
    }

    fn clear_recent_committed(&mut self) {
        self.recent_committed.clear();
        self.recent_committed_at_ms = 0;
        self.surrounding_before.clear();
        self.surrounding_before_at_ms = 0;
    }

    fn update_surrounding_before(&mut self, raw: &str, now: u64) {
        if self.state.is_protected() {
            self.surrounding_before.clear();
            self.surrounding_before_at_ms = 0;
            return;
        }
        let cleaned = sanitize_surrounding_before(raw);
        if cleaned.is_empty() {
            self.surrounding_before.clear();
            self.surrounding_before_at_ms = 0;
        } else {
            self.surrounding_before = cleaned;
            self.surrounding_before_at_ms = now;
        }
    }

    fn record_commit(&mut self, text: &str, now: u64) {
        if text.is_empty() || self.state.is_protected() {
            return;
        }
        if self.recent_committed_at_ms > 0
            && now.saturating_sub(self.recent_committed_at_ms) > RECENT_COMMIT_TTL_MS
        {
            self.recent_committed.clear();
        }
        self.recent_committed.push_str(text);
        let char_count = self.recent_committed.chars().count();
        if char_count > RECENT_COMMIT_MAX_CHARS {
            self.recent_committed = self
                .recent_committed
                .chars()
                .skip(char_count - RECENT_COMMIT_MAX_CHARS)
                .collect();
        }
        self.recent_committed_at_ms = now;
    }

    fn fresh_recent_committed(&mut self, now: u64) -> String {
        if !self.surrounding_before.is_empty() {
            if self.surrounding_before_at_ms > 0
                && now.saturating_sub(self.surrounding_before_at_ms) <= RECENT_COMMIT_TTL_MS
            {
                return self.surrounding_before.clone();
            }
            self.surrounding_before.clear();
            self.surrounding_before_at_ms = 0;
        }
        if self.recent_committed.is_empty() {
            return String::new();
        }
        if self.recent_committed_at_ms > 0
            && now.saturating_sub(self.recent_committed_at_ms) > RECENT_COMMIT_TTL_MS
        {
            self.recent_committed.clear();
            self.recent_committed_at_ms = 0;
            return String::new();
        }
        self.recent_committed.clone()
    }
}

#[derive(Default)]
struct SessionTable {
    sessions: HashMap<u64, ActiveSession>,
    focused_session_id: Option<u64>,
}

/// 统一管理多宿主应用 TSF 会话、焦点追踪、AI 增强交互仲裁与语音主动推送通道。
pub(crate) struct SessionManager {
    table: Mutex<SessionTable>,
    next_session_id: AtomicU64,
    enabled: AtomicBool,
    shift_toggle_en: AtomicBool,
    settings: RwLock<ImeSettings>,
    snippets: RwLock<Vec<ImeSnippetEntry>>,
    engine: Mutex<Arc<dyn ImeEngine>>,
    ui_observer: Mutex<Option<CandidateUiObserver>>,
    event_observer: Mutex<Option<SessionEventObserver>>,
    correction_ready: fn() -> bool,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self {
            table: Mutex::new(SessionTable::default()),
            next_session_id: AtomicU64::new(1),
            enabled: AtomicBool::new(false),
            shift_toggle_en: AtomicBool::new(true),
            settings: RwLock::new(ImeSettings::default()),
            snippets: RwLock::new(Vec::new()),
            engine: Mutex::new(Arc::new(LoopbackEngine::default())),
            ui_observer: Mutex::new(None),
            event_observer: Mutex::new(None),
            correction_ready: crate::providers::local_llm::is_ime_model_ready,
        }
    }
}

fn verify_connection_owns_session(
    req_session_id: u64,
    conn_session_id: Option<u64>,
) -> Option<u64> {
    match conn_session_id {
        Some(owned) if owned != 0 && owned == req_session_id => Some(owned),
        _ => None,
    }
}

impl SessionManager {
    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
        if !enabled {
            self.notify_ui(CandidateUiUpdate::Hide);
        }
    }

    pub(crate) fn set_snippets(&self, entries: Vec<ImeSnippetEntry>) {
        if let Ok(mut guard) = self.snippets.write() {
            *guard = entries;
        }
    }

    fn maybe_inject_snippet_candidates(
        &self,
        active: &mut ActiveSession,
        data: &mut KeyResponseData,
    ) -> bool {
        if active.state.is_protected() || active.state.ascii_mode || !data.composing {
            return false;
        }
        let Ok(snippets) = self.snippets.read() else {
            return false;
        };
        if let Some(targets) = apply_snippet_candidates_to_response(data, &snippets) {
            active.ai_candidates_override = Some(targets);
            active.ai_highlighted = 0;
            // 任意短语命中（含首位与次级位）均抑制当帧异步 AI 重排，避免重排覆写短语索引映射。
            return true;
        }
        false
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub(crate) fn set_settings(&self, next: ImeSettings) {
        let normalized = next.normalized();
        self.shift_toggle_en
            .store(normalized.shift_toggle_en, Ordering::Release);
        if let Ok(mut guard) = self.settings.write() {
            let changed = guard.ranking_mode != normalized.ranking_mode;
            *guard = normalized;
            drop(guard);
            if changed {
                if let Ok(mut table) = self.table.lock() {
                    for active in table.sessions.values_mut() {
                        active.bump_revision();
                        // 已展示的选词映射仍对应当前组字，下一次编辑时再清除。
                        if !active.state.composing {
                            active.clear_ai_transient();
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn current_settings(&self) -> ImeSettings {
        self.settings
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_engine(&self, engine: Arc<dyn ImeEngine>) {
        if let Ok(mut guard) = self.engine.lock() {
            *guard = engine;
        }
    }

    pub(crate) fn set_candidate_observer(&self, observer: Option<CandidateUiObserver>) {
        if let Ok(mut guard) = self.ui_observer.lock() {
            *guard = observer;
        }
    }

    pub(crate) fn set_event_observer(&self, observer: Option<SessionEventObserver>) {
        if let Ok(mut guard) = self.event_observer.lock() {
            *guard = observer;
        }
    }

    fn notify_ui(&self, update: CandidateUiUpdate) {
        let observer = self.ui_observer.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = observer {
            cb(update);
        }
    }

    fn notify_event(&self, event: SessionEvent) {
        let observer = self.event_observer.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = observer {
            cb(event);
        }
    }

    /// 后台 AI 重排完成后的异步回填：严格校验会话聚焦、非受保护态且击键版本未过期。
    pub(crate) fn apply_ai_rerank(
        &self,
        session_id: u64,
        key_revision: u64,
        result: RerankResult,
    ) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let ui_update = {
            let Ok(mut table) = self.table.lock() else {
                return false;
            };
            if table.focused_session_id != Some(session_id) {
                return false;
            }
            let Some(active) = table.sessions.get_mut(&session_id) else {
                return false;
            };
            if active.state.is_protected()
                || active.state.ascii_mode
                || !active.state.composing
                || active.key_revision != key_revision
            {
                return false;
            }
            active.ai_candidates_override = Some(result.targets);
            active.ai_highlighted = result.response.highlighted;
            active.last_response = Some(result.response.clone());
            CandidateUiUpdate::Sync {
                response: result.response,
                caret: active.state.caret_rect,
                ai_hint: AiHintState::None,
            }
        };
        self.notify_ui(ui_update);
        true
    }

    /// 后台停顿灰字续写就绪后的异步回填：严格校验组合拼音为空且击键版本未过期。
    pub(crate) fn apply_ai_completion(
        &self,
        session_id: u64,
        key_revision: u64,
        ghost_text: String,
    ) -> bool {
        if !self.is_enabled() || ghost_text.is_empty() {
            return false;
        }
        let ui_update = {
            let Ok(mut table) = self.table.lock() else {
                return false;
            };
            if table.focused_session_id != Some(session_id) {
                return false;
            }
            let Some(active) = table.sessions.get_mut(&session_id) else {
                return false;
            };
            if active.state.is_protected()
                || active.state.ascii_mode
                || active.state.composing
                || !active.state.preedit.is_empty()
                || active.key_revision != key_revision
            {
                return false;
            }
            active.active_completion = Some(ghost_text.clone());
            CandidateUiUpdate::Sync {
                response: KeyResponseData::default(),
                caret: active.state.caret_rect,
                ai_hint: AiHintState::CompletionPreview { ghost_text },
            }
        };
        self.notify_ui(ui_update);
        true
    }

    /// 后台触发式错拼音/同音专词整句纠错完成后的异步回填。
    pub(crate) fn apply_ai_correction(
        &self,
        session_id: u64,
        key_revision: u64,
        suggestion: Option<String>,
    ) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let ui_update = {
            let Ok(mut table) = self.table.lock() else {
                return false;
            };
            if table.focused_session_id != Some(session_id) {
                return false;
            }
            let Some(active) = table.sessions.get_mut(&session_id) else {
                return false;
            };
            if active.state.is_protected()
                || active.state.ascii_mode
                || !active.state.composing
                || active.key_revision != key_revision
            {
                return false;
            }
            match suggestion {
                Some(text) if !text.is_empty() => {
                    let base = active
                        .last_response
                        .clone()
                        .unwrap_or_else(|| KeyResponseData {
                            eaten: true,
                            preedit: active.state.preedit.clone(),
                            cursor: active.state.preedit.chars().count() as i32,
                            composing: true,
                            ..Default::default()
                        });
                    let prev_targets = active.ai_candidates_override.clone();
                    let (updated, raw_targets) = inject_correction_candidate(&base, &text);
                    // 保留既有覆盖层（如快捷短语）的真实选词目标，防止后续候选索引错位。
                    let targets = if let Some(existing) = prev_targets {
                        raw_targets
                            .into_iter()
                            .map(|item| match item {
                                CandidateOverrideTarget::EngineIndex(idx) => existing
                                    .get(idx)
                                    .cloned()
                                    .unwrap_or(CandidateOverrideTarget::EngineIndex(idx)),
                                other => other,
                            })
                            .collect()
                    } else {
                        raw_targets
                    };
                    active.ai_candidates_override = Some(targets);
                    active.ai_highlighted = 0;
                    active.last_response = Some(updated.clone());
                    CandidateUiUpdate::Sync {
                        response: updated,
                        caret: active.state.caret_rect,
                        ai_hint: AiHintState::CorrectionReady { suggestion: text },
                    }
                }
                _ => {
                    if let Some(base) = active.last_response.clone() {
                        CandidateUiUpdate::Sync {
                            response: base,
                            caret: active.state.caret_rect,
                            ai_hint: AiHintState::None,
                        }
                    } else {
                        CandidateUiUpdate::Hide
                    }
                }
            }
        };
        self.notify_ui(ui_update);
        true
    }

    /// 处理用户在原生候选条上鼠标点选候选项、悬停高亮或点击翻页的回调（不抢焦点）。
    pub(crate) fn handle_candidate_bar_action(
        &self,
        action: sayit_overlay_core::ime_candidate::CandidateAction,
    ) {
        use sayit_overlay_core::ime_candidate::CandidateAction;
        if !self.is_enabled() {
            return;
        }
        let engine = self.current_engine();
        let outcome = {
            let Ok(mut table) = self.table.lock() else {
                return;
            };
            let Some(sid) = table.focused_session_id else {
                return;
            };
            let Some(active) = table.sessions.get_mut(&sid) else {
                return;
            };
            if active.state.is_protected() {
                return;
            }
            let now = now_ms();
            active.state.last_active_ms = now;
            let mut pending_snippet_template: Option<String> = None;
            let mut snippet_injected = false;
            let resp = match action {
                CandidateAction::SelectCandidate(idx) => {
                    let target = active
                        .ai_candidates_override
                        .as_ref()
                        .and_then(|list| list.get(idx))
                        .cloned();
                    active.clear_ai_transient();
                    active.bump_revision();
                    match target {
                        Some(CandidateOverrideTarget::EngineIndex(orig_idx)) => {
                            engine.select_candidate(&mut active.state, orig_idx)
                        }
                        Some(CandidateOverrideTarget::CommitSynthesized(chosen)) => {
                            let mut cleared = engine.clear_composition(&mut active.state);
                            cleared.eaten = true;
                            cleared.commit = chosen;
                            cleared
                        }
                        Some(CandidateOverrideTarget::CommitSnippet(template)) => {
                            // 仅在锁内清组合串，释放会话锁后再渲染动态变量（如剪贴板）以防阻塞。
                            pending_snippet_template = Some(template);
                            let mut cleared = engine.clear_composition(&mut active.state);
                            cleared.eaten = true;
                            cleared.commit.clear();
                            cleared
                        }
                        None => engine.select_candidate(&mut active.state, idx),
                    }
                }
                CandidateAction::HoverCandidate(idx) => {
                    if let Some(override_list) = active.ai_candidates_override.as_ref() {
                        if idx < override_list.len() {
                            active.ai_highlighted = idx;
                            if let Some(last) = active.last_response.as_mut() {
                                last.highlighted = idx;
                            }
                            active.last_response.clone().unwrap_or_default()
                        } else {
                            active.last_response.clone().unwrap_or_default()
                        }
                    } else {
                        engine.highlight_candidate(&mut active.state, idx)
                    }
                }
                CandidateAction::PrevPage => {
                    active.clear_ai_transient();
                    active.bump_revision();
                    let mut paged = engine.change_page(&mut active.state, true);
                    snippet_injected = self.maybe_inject_snippet_candidates(active, &mut paged);
                    paged
                }
                CandidateAction::NextPage => {
                    active.clear_ai_transient();
                    active.bump_revision();
                    engine.change_page(&mut active.state, false)
                }
            };
            if !resp.commit.is_empty() {
                active.record_commit(&resp.commit, now);
            }
            active.last_response = resp.composing.then(|| resp.clone());
            let key_rev = active.key_revision;
            let recent = active.fresh_recent_committed(now);
            let sess_snap = active.state.clone();
            Some((
                sid,
                active.push_tx.clone(),
                active.state.caret_rect,
                resp,
                pending_snippet_template,
                snippet_injected,
                key_rev,
                recent,
                sess_snap,
            ))
        };

        if let Some((
            sid,
            push_tx,
            caret,
            mut resp,
            pending_snippet_template,
            snippet_injected,
            key_rev,
            recent,
            sess_snap,
        )) = outcome
        {
            if let Some(template) = pending_snippet_template {
                let rendered = crate::application::snippets::render_snippet_content(&template);
                if !rendered.is_empty() {
                    if let Ok(mut table) = self.table.lock() {
                        if let Some(active) = table.sessions.get_mut(&sid) {
                            active.record_commit(&rendered, now_ms());
                        }
                    }
                }
                resp.commit = rendered;
            }
            if !resp.commit.is_empty() {
                let _ = push_tx.try_send(ServerPush::commit_text(sid, &resp.commit));
            }
            if resp.composing && !resp.preedit.is_empty() {
                if matches!(
                    action,
                    CandidateAction::SelectCandidate(_)
                        | CandidateAction::PrevPage
                        | CandidateAction::NextPage
                ) {
                    let _ = push_tx.try_send(ServerPush::set_composition(
                        sid,
                        &resp.preedit,
                        resp.cursor,
                    ));
                }
                self.notify_ui(CandidateUiUpdate::Sync {
                    response: resp.clone(),
                    caret,
                    ai_hint: AiHintState::None,
                });
            } else {
                if resp.commit.is_empty() && matches!(action, CandidateAction::SelectCandidate(_)) {
                    let _ = push_tx.try_send(ServerPush::cancel_composition(sid));
                }
                self.notify_ui(CandidateUiUpdate::Hide);
            }
            if !matches!(action, CandidateAction::HoverCandidate(_)) {
                self.notify_event(SessionEvent::KeyActivity {
                    session: sess_snap,
                    key_revision: key_rev,
                    response: resp,
                    recent_committed: recent,
                    suppress_rerank: snippet_injected
                        || matches!(action, CandidateAction::PrevPage | CandidateAction::NextPage),
                });
            }
        }
    }

    fn current_engine(&self) -> Arc<dyn ImeEngine> {
        self.engine
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| Arc::new(LoopbackEngine::default()))
    }

    pub(crate) fn active_session_count(&self) -> usize {
        self.table.lock().map(|t| t.sessions.len()).unwrap_or(0)
    }

    pub(crate) fn focused_session_snapshot(&self) -> Option<ImeSessionState> {
        let table = self.table.lock().ok()?;
        let sid = table.focused_session_id?;
        table.sessions.get(&sid).map(|s| s.state.clone())
    }

    pub(crate) fn remove_session(&self, session_id: u64) {
        let was_focused = if let Ok(mut table) = self.table.lock() {
            table.sessions.remove(&session_id);
            if table.focused_session_id == Some(session_id) {
                table.focused_session_id = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        self.current_engine().on_session_removed(session_id);
        self.notify_event(SessionEvent::SessionRemoved(session_id));
        if was_focused {
            self.notify_ui(CandidateUiUpdate::Hide);
        }
    }

    pub(crate) fn prune_stale_sessions(&self, max_idle_ms: u64) -> usize {
        let cutoff = now_ms().saturating_sub(max_idle_ms);
        let stale_ids: Vec<u64> = {
            let Ok(mut table) = self.table.lock() else {
                return 0;
            };
            let ids: Vec<u64> = table
                .sessions
                .iter()
                .filter(|(_, s)| s.push_tx.is_closed() || s.state.last_active_ms < cutoff)
                .map(|(&id, _)| id)
                .collect();
            for id in &ids {
                table.sessions.remove(id);
                if table.focused_session_id == Some(*id) {
                    table.focused_session_id = None;
                }
            }
            ids
        };
        let engine = self.current_engine();
        for id in &stale_ids {
            engine.on_session_removed(*id);
            self.notify_event(SessionEvent::SessionRemoved(*id));
        }
        stale_ids.len()
    }

    pub(crate) fn handle_request(
        &self,
        req: ClientRequest,
        push_tx: &mpsc::Sender<ServerPush>,
        conn_session_id: &mut Option<u64>,
    ) -> ServerResponse {
        if req.v != PROTOCOL_VERSION {
            return ServerResponse::err(
                req.id,
                ERR_UNSUPPORTED_VERSION,
                format!("不支持的协议版本：{}", req.v),
            );
        }
        if !self.is_enabled() && req.op != "end_session" {
            return ServerResponse::err(req.id, ERR_IME_DISABLED, "输入法已关闭");
        }

        let engine = self.current_engine();
        let shift_toggle = self.shift_toggle_en.load(Ordering::Acquire);

        match req.op.as_str() {
            "start_session" => {
                let payload: StartSessionPayload = match serde_json::from_value(req.payload) {
                    Ok(p) => p,
                    Err(e) => {
                        return ServerResponse::err(
                            req.id,
                            ERR_INVALID_FRAME,
                            format!("start_session 参数无效：{e}"),
                        );
                    }
                };
                self.prune_stale_sessions(DEFAULT_STALE_SESSION_MS);
                let sid = self.next_session_id.fetch_add(1, Ordering::AcqRel);
                let state = ImeSessionState {
                    session_id: sid,
                    app_name: payload.app_name,
                    pid: payload.pid,
                    tid: payload.tid,
                    hwnd: payload.hwnd,
                    arch: payload.arch,
                    caret_rect: None,
                    is_immersive: payload.is_immersive,
                    is_password: payload.is_password,
                    is_readonly: false,
                    ascii_mode: false,
                    full_shape: false,
                    composing: false,
                    preedit: String::new(),
                    last_active_ms: now_ms(),
                };
                let status = ImeStatusPayload {
                    ascii_mode: state.ascii_mode,
                    composing: state.composing,
                    disabled: false,
                    full_shape: state.full_shape,
                    schema_id: engine.schema_id(),
                    schema_name: engine.schema_name(),
                };
                let replaced_prev = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let prev = conn_session_id.take();
                    if let Some(prev_sid) = prev {
                        table.sessions.remove(&prev_sid);
                        if table.focused_session_id == Some(prev_sid) {
                            table.focused_session_id = None;
                        }
                    }
                    table.sessions.insert(
                        sid,
                        ActiveSession::new(state, push_tx.clone()),
                    );
                    *conn_session_id = Some(sid);
                    prev
                };
                if let Some(prev_sid) = replaced_prev {
                    engine.on_session_removed(prev_sid);
                }
                ServerResponse::ok(
                    req.id,
                    serde_json::json!({
                        "session_id": sid,
                        "status": status,
                        "config": ImeConfigPayload::default(),
                    }),
                )
            }
            "end_session" => {
                let target_sid = if req.session_id == 0 {
                    *conn_session_id
                } else {
                    verify_connection_owns_session(req.session_id, *conn_session_id)
                };
                let Some(sid) = target_sid else {
                    if req.session_id != 0 {
                        return ServerResponse::err(
                            req.id,
                            ERR_SESSION_NOT_FOUND,
                            "会话不存在或不属于当前连接",
                        );
                    }
                    return ServerResponse::ok(req.id, serde_json::json!({}));
                };
                self.remove_session(sid);
                *conn_session_id = None;
                ServerResponse::ok(req.id, serde_json::json!({}))
            }
            "echo" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let exists = self
                    .table
                    .lock()
                    .map(|mut table| {
                        if let Some(s) = table.sessions.get_mut(&sid) {
                            s.state.last_active_ms = now_ms();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !exists {
                    return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                }
                ServerResponse::ok(
                    req.id,
                    serde_json::json!({
                        "session_id": sid,
                        "enabled": self.is_enabled(),
                    }),
                )
            }
            "focus_in" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let payload: FocusInPayload = match serde_json::from_value(req.payload) {
                    Ok(p) => p,
                    Err(e) => {
                        return ServerResponse::err(
                            req.id,
                            ERR_INVALID_FRAME,
                            format!("focus_in 参数无效：{e}"),
                        );
                    }
                };
                let (status, entered_protected, focused_snap) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    let window_changed = active.state.hwnd != payload.hwnd
                        || (payload.pid != 0 && active.state.pid != payload.pid);
                    active.state.hwnd = payload.hwnd;
                    if payload.pid != 0 {
                        active.state.pid = payload.pid;
                    }
                    if payload.tid != 0 {
                        active.state.tid = payload.tid;
                    }
                    active.state.is_password = payload.is_password;
                    active.state.is_readonly = payload.is_readonly;
                    active.state.is_immersive = payload.is_immersive;
                    active.state.last_active_ms = now_ms();
                    let protected = active.state.is_protected();
                    active.clear_ai_transient();
                    active.bump_revision();
                    if protected || window_changed {
                        active.clear_recent_committed();
                    }
                    if protected {
                        active.state.preedit.clear();
                        active.state.composing = false;
                        active.last_response = None;
                    }
                    let status = ImeStatusPayload {
                        ascii_mode: active.state.ascii_mode,
                        composing: active.state.composing,
                        disabled: protected,
                        full_shape: active.state.full_shape,
                        schema_id: engine.schema_id().to_string(),
                        schema_name: engine.schema_name().to_string(),
                    };
                    let focused_snap = active.state.clone();
                    table.focused_session_id = Some(sid);
                    (status, protected, focused_snap)
                };
                if entered_protected {
                    engine.on_session_removed(sid);
                    self.notify_ui(CandidateUiUpdate::Hide);
                }
                self.notify_event(SessionEvent::FocusIn(focused_snap));
                ServerResponse::ok(
                    req.id,
                    serde_json::json!({
                        "status": status,
                        "config": ImeConfigPayload::default(),
                    }),
                )
            }
            "focus_out" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let _payload: FocusOutPayload =
                    serde_json::from_value(req.payload).unwrap_or_default();
                let lost_focus = if let Ok(mut table) = self.table.lock() {
                    if let Some(active) = table.sessions.get_mut(&sid) {
                        active.state.last_active_ms = now_ms();
                        active.clear_ai_transient();
                        active.clear_recent_committed();
                        active.bump_revision();
                    }
                    if table.focused_session_id == Some(sid) {
                        table.focused_session_id = None;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if lost_focus {
                    self.notify_ui(CandidateUiUpdate::Hide);
                    self.notify_event(SessionEvent::FocusOut(sid));
                }
                ServerResponse::ok(req.id, serde_json::json!({}))
            }
            "update_input_pos" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let payload: UpdateInputPosPayload = match serde_json::from_value(req.payload) {
                    Ok(p) => p,
                    Err(e) => {
                        return ServerResponse::err(
                            req.id,
                            ERR_INVALID_FRAME,
                            format!("update_input_pos 参数无效：{e}"),
                        );
                    }
                };
                let moved_rect = if let Ok(mut table) = self.table.lock() {
                    let is_focused = table.focused_session_id == Some(sid);
                    if let Some(active) = table.sessions.get_mut(&sid) {
                        let rect = InputRect {
                            left: payload.left,
                            top: payload.top,
                            right: payload.right,
                            bottom: payload.bottom,
                        };
                        active.state.caret_rect = Some(rect);
                        if payload.hwnd != 0 {
                            active.state.hwnd = payload.hwnd;
                        }
                        let now = now_ms();
                        active.state.last_active_ms = now;
                        if let Some(before) = payload.before_caret.as_deref() {
                            active.update_surrounding_before(before, now);
                        }
                        (is_focused
                            && (active.state.composing || active.active_completion.is_some()))
                            .then_some(rect)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(rect) = moved_rect {
                    self.notify_ui(CandidateUiUpdate::MoveCaret(rect));
                }
                ServerResponse::ok(req.id, serde_json::json!({}))
            }
            "key_event" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let payload: KeyEventPayload = match serde_json::from_value(req.payload) {
                    Ok(p) => p,
                    Err(e) => {
                        return ServerResponse::err(
                            req.id,
                            ERR_INVALID_FRAME,
                            format!("key_event 参数无效：{e}"),
                        );
                    }
                };
                let settings_snapshot = self.current_settings();
                let is_release = payload.is_key_up
                    || (payload.mask & (IBUS_RELEASE_MASK | RIME_RELEASE_MASK)) != 0;
                let has_cmd_mod =
                    (payload.mask & (IBUS_CONTROL_MASK | IBUS_ALT_MASK | IBUS_SUPER_MASK)) != 0;
                let is_ctrl_enter = !is_release
                    && matches!(payload.keycode, IBUS_RETURN | IBUS_KP_ENTER)
                    && (payload.mask & IBUS_CONTROL_MASK) != 0
                    && (payload.mask & (IBUS_ALT_MASK | IBUS_SUPER_MASK)) == 0;

                enum KeyOutcome {
                    Normal {
                        data: KeyResponseData,
                        caret: Option<InputRect>,
                        ai_hint: AiHintState,
                        event: Option<SessionEvent>,
                    },
                    SnippetCommit {
                        session_id: u64,
                        template: String,
                        data: KeyResponseData,
                        caret: Option<InputRect>,
                        session: ImeSessionState,
                        key_revision: u64,
                        recent_committed: String,
                    },
                    Protected,
                    NotFound,
                    LockErr,
                }

                let outcome = {
                    match self.table.lock() {
                        Err(_) => KeyOutcome::LockErr,
                        Ok(mut table) => match table.sessions.get_mut(&sid) {
                            None => KeyOutcome::NotFound,
                            Some(active) => {
                                let now = now_ms();
                                active.state.last_active_ms = now;
                                if active.state.is_protected() {
                                    active.clear_ai_transient();
                                    active.clear_recent_committed();
                                    active.bump_revision();
                                    KeyOutcome::Protected
                                } else {
                                    let context = if settings_snapshot.ranking_mode.uses_msime()
                                        && !is_release
                                    {
                                        active.fresh_recent_committed(now)
                                    } else {
                                        String::new()
                                    };
                                    // 1. 句末灰字续写仲裁：仅当有续写可见且无任何修饰键（含 Shift）按 Tab 才采纳；
                                    //    无续写时或 Shift+Tab 时 100% 放行不误上屏。
                                    let no_mods =
                                        !has_cmd_mod && (payload.mask & IBUS_SHIFT_MASK) == 0;
                                    if !is_release && active.active_completion.is_some() {
                                        if payload.keycode == IBUS_TAB && no_mods {
                                            let ghost =
                                                active.active_completion.take().unwrap_or_default();
                                            active.clear_ai_transient();
                                            let key_rev = active.bump_revision();
                                            active.record_commit(&ghost, now);
                                            let data = KeyResponseData {
                                                eaten: true,
                                                commit: ghost,
                                                status: ImeStatusPayload {
                                                    ascii_mode: active.state.ascii_mode,
                                                    composing: false,
                                                    disabled: false,
                                                    full_shape: active.state.full_shape,
                                                    schema_id: engine.schema_id(),
                                                    schema_name: engine.schema_name(),
                                                },
                                                ..Default::default()
                                            };
                                            let recent = active.fresh_recent_committed(now);
                                            KeyOutcome::Normal {
                                                data: data.clone(),
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::None,
                                                event: Some(SessionEvent::KeyActivity {
                                                    session: active.state.clone(),
                                                    key_revision: key_rev,
                                                    response: data,
                                                    recent_committed: recent,
                                                    suppress_rerank: false,
                                                }),
                                            }
                                        } else if payload.keycode == IBUS_ESCAPE && no_mods {
                                            active.clear_ai_transient();
                                            let key_rev = active.bump_revision();
                                            let data = KeyResponseData {
                                                eaten: true,
                                                status: ImeStatusPayload {
                                                    ascii_mode: active.state.ascii_mode,
                                                    composing: false,
                                                    disabled: false,
                                                    full_shape: active.state.full_shape,
                                                    schema_id: engine.schema_id(),
                                                    schema_name: engine.schema_name(),
                                                },
                                                ..Default::default()
                                            };
                                            let recent = active.fresh_recent_committed(now);
                                            KeyOutcome::Normal {
                                                data: data.clone(),
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::None,
                                                event: Some(SessionEvent::KeyActivity {
                                                    session: active.state.clone(),
                                                    key_revision: key_rev,
                                                    response: data,
                                                    recent_committed: recent,
                                                    suppress_rerank: false,
                                                }),
                                            }
                                        } else {
                                            // 任意其他键（含 Shift+Tab）静默取消续写并继续正常处理原键。
                                            active.active_completion = None;
                                            let key_rev = active.bump_revision();
                                            let mut data = engine.process_key(
                                                &mut active.state,
                                                payload,
                                                shift_toggle,
                                                &context,
                                            );
                                            let snippet_top = self
                                                .maybe_inject_snippet_candidates(active, &mut data);
                                            if !data.commit.is_empty() {
                                                active.record_commit(&data.commit, now);
                                            }
                                            active.last_response =
                                                data.composing.then(|| data.clone());
                                            let recent = active.fresh_recent_committed(now);
                                            KeyOutcome::Normal {
                                                data: data.clone(),
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::None,
                                                event: Some(SessionEvent::KeyActivity {
                                                    session: active.state.clone(),
                                                    key_revision: key_rev,
                                                    response: data,
                                                    recent_committed: recent,
                                                    suppress_rerank: snippet_top,
                                                }),
                                            }
                                        }
                                    } else if is_ctrl_enter {
                                        // 2. Ctrl+Enter 仅在组合态触发错拼音/同音专词整句纠错，
                                        //    非组合态 100% 放行不劫持聊天发送快捷键。
                                        if can_trigger_correction(&settings_snapshot, &active.state)
                                            && (self.correction_ready)()
                                        {
                                            let recent = active.fresh_recent_committed(now);
                                            let key_rev = active.bump_revision();
                                            let engine_candidates = active
                                                .last_response
                                                .as_ref()
                                                .map(|r| {
                                                    r.candidates
                                                        .iter()
                                                        .take(3)
                                                        .map(|c| c.text.clone())
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            let input = CorrectionInput {
                                                preedit: active.state.preedit.clone(),
                                                engine_candidates,
                                                recent_committed: recent,
                                            };
                                            let mut data = active
                                                .last_response
                                                .clone()
                                                .unwrap_or_else(|| KeyResponseData {
                                                    composing: active.state.composing,
                                                    preedit: active.state.preedit.clone(),
                                                    cursor: active.state.preedit.chars().count()
                                                        as i32,
                                                    status: ImeStatusPayload {
                                                        ascii_mode: active.state.ascii_mode,
                                                        composing: active.state.composing,
                                                        disabled: false,
                                                        full_shape: active.state.full_shape,
                                                        schema_id: engine.schema_id(),
                                                        schema_name: engine.schema_name(),
                                                    },
                                                    ..Default::default()
                                                });
                                            data.eaten = true;
                                            data.commit.clear();
                                            KeyOutcome::Normal {
                                                data,
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::CorrectionPending,
                                                event: Some(SessionEvent::CorrectionRequested {
                                                    session: active.state.clone(),
                                                    key_revision: key_rev,
                                                    input,
                                                }),
                                            }
                                        } else {
                                            active.clear_ai_transient();
                                            let key_rev = active.bump_revision();
                                            let mut data = engine.process_key(
                                                &mut active.state,
                                                payload,
                                                shift_toggle,
                                                &context,
                                            );
                                            let snippet_top = self
                                                .maybe_inject_snippet_candidates(active, &mut data);
                                            if !data.commit.is_empty() {
                                                active.record_commit(&data.commit, now);
                                            }
                                            active.last_response =
                                                data.composing.then(|| data.clone());
                                            let recent = active.fresh_recent_committed(now);
                                            KeyOutcome::Normal {
                                                data: data.clone(),
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::None,
                                                event: Some(SessionEvent::KeyActivity {
                                                    session: active.state.clone(),
                                                    key_revision: key_rev,
                                                    response: data,
                                                    recent_committed: recent,
                                                    suppress_rerank: snippet_top,
                                                }),
                                            }
                                        }
                                    } else if !is_release
                                        && active.state.composing
                                        && is_composition_breaking_shortcut(&payload)
                                    {
                                        // 组合态下用户按下 Ctrl+A/X/V/Z/Y：同步清空输入法组合串并放行给宿主，
                                        // TSF 侧会在放行前先结束并清掉内联拼音，随后宿主执行全选/删除等操作。
                                        active.clear_ai_transient();
                                        let key_rev = active.bump_revision();
                                        let mut data =
                                            engine.clear_composition(&mut active.state);
                                        data.eaten = false;
                                        data.commit.clear();
                                        active.last_response = None;
                                        let recent = active.fresh_recent_committed(now);
                                        KeyOutcome::Normal {
                                            data: data.clone(),
                                            caret: active.state.caret_rect,
                                            ai_hint: AiHintState::None,
                                            event: Some(SessionEvent::KeyActivity {
                                                session: active.state.clone(),
                                                key_revision: key_rev,
                                                response: data,
                                                recent_committed: recent,
                                                suppress_rerank: true,
                                            }),
                                        }
                                    } else if !is_release
                                        && no_mods
                                        && active.state.composing
                                        && active.ai_candidates_override.is_some()
                                        && (payload.keycode == IBUS_SPACE
                                            || (0x31..=0x39).contains(&payload.keycode)
                                            || (payload.keycode == 0x30
                                                && active.ai_candidates_override.as_ref().is_some_and(|v| v.len() == 10))
                                            || matches!(
                                                payload.keycode,
                                                IBUS_LEFT | IBUS_UP | IBUS_RIGHT | IBUS_DOWN
                                            ))
                                    {
                                        // 3. AI 重排/纠错覆盖层生效时的选词与方向键高亮一致性仲裁：
                                        //    重排项委托 engine.select_candidate(orig_idx) 保留剩余拼音与词频学习，
                                        //    仅纠错合成整句才清空组合串提交。
                                        let list = active
                                            .ai_candidates_override
                                            .clone()
                                            .unwrap_or_default();
                                        if matches!(
                                            payload.keycode,
                                            IBUS_LEFT | IBUS_UP | IBUS_RIGHT | IBUS_DOWN
                                        ) {
                                            let cur = active.ai_highlighted;
                                            let next = match payload.keycode {
                                                IBUS_LEFT | IBUS_UP => cur.saturating_sub(1),
                                                _ => (cur + 1).min(list.len().saturating_sub(1)),
                                            };
                                            active.ai_highlighted = next;
                                            if let Some(last) = active.last_response.as_mut() {
                                                last.highlighted = next;
                                            }
                                            let mut data =
                                                active.last_response.clone().unwrap_or_default();
                                            data.eaten = true;
                                            data.commit.clear();
                                            KeyOutcome::Normal {
                                                data,
                                                caret: active.state.caret_rect,
                                                ai_hint: AiHintState::None,
                                                event: None,
                                            }
                                        } else {
                                            let pick_idx = if payload.keycode == IBUS_SPACE {
                                                active.ai_highlighted
                                            } else if payload.keycode == 0x30 {
                                                9
                                            } else {
                                                (payload.keycode - 0x31) as usize
                                            };
                                            if let Some(target) = list.get(pick_idx).cloned() {
                                                active.clear_ai_transient();
                                                let key_rev = active.bump_revision();
                                                let mut pending_snippet_template: Option<String> = None;
                                                let data = match target {
                                                    CandidateOverrideTarget::EngineIndex(
                                                        orig_idx,
                                                    ) => engine.select_candidate(
                                                        &mut active.state,
                                                        orig_idx,
                                                    ),
                                                    CandidateOverrideTarget::CommitSynthesized(
                                                        chosen,
                                                    ) => {
                                                        let mut cleared = engine
                                                            .clear_composition(&mut active.state);
                                                        cleared.eaten = true;
                                                        cleared.commit = chosen;
                                                        cleared
                                                    }
                                                    CandidateOverrideTarget::CommitSnippet(
                                                        template,
                                                    ) => {
                                                        pending_snippet_template = Some(template);
                                                        let mut cleared = engine
                                                            .clear_composition(&mut active.state);
                                                        cleared.eaten = true;
                                                        cleared.commit.clear();
                                                        cleared
                                                    }
                                                };
                                                if !data.commit.is_empty() {
                                                    active.record_commit(&data.commit, now);
                                                }
                                                active.last_response =
                                                    data.composing.then(|| data.clone());
                                                let recent = active.fresh_recent_committed(now);
                                                if let Some(template) = pending_snippet_template {
                                                    KeyOutcome::SnippetCommit {
                                                        session_id: req.session_id,
                                                        template,
                                                        data,
                                                        caret: active.state.caret_rect,
                                                        session: active.state.clone(),
                                                        key_revision: key_rev,
                                                        recent_committed: recent,
                                                    }
                                                } else {
                                                    KeyOutcome::Normal {
                                                        data: data.clone(),
                                                        caret: active.state.caret_rect,
                                                        ai_hint: AiHintState::None,
                                                        event: Some(SessionEvent::KeyActivity {
                                                            session: active.state.clone(),
                                                            key_revision: key_rev,
                                                            response: data,
                                                            recent_committed: recent,
                                                            suppress_rerank: false,
                                                        }),
                                                    }
                                                }
                                            } else {
                                                active.clear_ai_transient();
                                                let key_rev = active.bump_revision();
                                                let data = engine.process_key(
                                                    &mut active.state,
                                                    payload,
                                                    shift_toggle,
                                                    &context,
                                                );
                                                if !data.commit.is_empty() {
                                                    active.record_commit(&data.commit, now);
                                                }
                                                active.last_response =
                                                    data.composing.then(|| data.clone());
                                                let recent = active.fresh_recent_committed(now);
                                                KeyOutcome::Normal {
                                                    data: data.clone(),
                                                    caret: active.state.caret_rect,
                                                    ai_hint: AiHintState::None,
                                                    event: Some(SessionEvent::KeyActivity {
                                                        session: active.state.clone(),
                                                        key_revision: key_rev,
                                                        response: data,
                                                        recent_committed: recent,
                                                        suppress_rerank: false,
                                                    }),
                                                }
                                            }
                                        }
                                    } else {
                                        // 5. 常规 L0 实时击键路径（零 AI 阻塞，< 5ms）。
                                        let is_candidate_nav = !is_release
                                            && active.state.composing
                                            && no_mods
                                            && matches!(
                                                payload.keycode,
                                                IBUS_LEFT
                                                    | IBUS_UP
                                                    | IBUS_RIGHT
                                                    | IBUS_DOWN
                                                    | IBUS_PAGE_UP
                                                    | IBUS_PAGE_DOWN
                                                    | IBUS_MINUS
                                                    | IBUS_EQUAL
                                            );
                                        if !is_release {
                                            active.clear_ai_transient();
                                        }
                                        let key_rev = if !is_release {
                                            active.bump_revision()
                                        } else {
                                            active.key_revision
                                        };
                                        let mut data = engine.process_key(
                                            &mut active.state,
                                            payload,
                                            shift_toggle,
                                            &context,
                                        );
                                        let snippet_top = if !is_release {
                                            self.maybe_inject_snippet_candidates(active, &mut data)
                                        } else {
                                            false
                                        };
                                        if !data.commit.is_empty() {
                                            active.record_commit(&data.commit, now);
                                        }
                                        if active.state.ascii_mode {
                                            active.clear_recent_committed();
                                        }
                                        active.last_response =
                                            data.composing.then(|| data.clone());
                                        let recent = active.fresh_recent_committed(now);
                                        let event = (!is_release).then(|| {
                                            SessionEvent::KeyActivity {
                                                session: active.state.clone(),
                                                key_revision: key_rev,
                                                response: data.clone(),
                                                recent_committed: recent,
                                                suppress_rerank: is_candidate_nav || snippet_top,
                                            }
                                        });
                                        KeyOutcome::Normal {
                                            data,
                                            caret: active.state.caret_rect,
                                            ai_hint: AiHintState::None,
                                            event,
                                        }
                                    }
                                }
                            }
                        },
                    }
                };

                match outcome {
                    KeyOutcome::LockErr => {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    }
                    KeyOutcome::NotFound => {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    }
                    KeyOutcome::Protected => {
                        self.notify_ui(CandidateUiUpdate::Hide);
                        return ServerResponse::err(
                            req.id,
                            ERR_PROTECTED_FIELD,
                            "密码框或只读字段禁止处理按键",
                        );
                    }
                    KeyOutcome::SnippetCommit {
                        session_id,
                        template,
                        mut data,
                        caret,
                        session,
                        key_revision,
                        recent_committed,
                    } => {
                        // 在释放会话锁后渲染动态变量（如剪贴板），避免阻塞输入法会话锁。
                        let rendered =
                            crate::application::snippets::render_snippet_content(&template);
                        if !rendered.is_empty() {
                            if let Ok(mut table) = self.table.lock() {
                                if let Some(active) = table.sessions.get_mut(&session_id) {
                                    active.record_commit(&rendered, now_ms());
                                }
                            }
                        }
                        data.commit = rendered;
                        self.notify_ui(if data.composing {
                            CandidateUiUpdate::Sync {
                                response: data.clone(),
                                caret,
                                ai_hint: AiHintState::None,
                            }
                        } else {
                            CandidateUiUpdate::Hide
                        });
                        self.notify_event(SessionEvent::KeyActivity {
                            session,
                            key_revision,
                            response: data.clone(),
                            recent_committed,
                            suppress_rerank: true,
                        });
                        ServerResponse::ok(
                            req.id,
                            serde_json::to_value(data).unwrap_or(Value::Null),
                        )
                    }
                    KeyOutcome::Normal {
                        data,
                        caret,
                        ai_hint,
                        event,
                    } => {
                        self.notify_ui(if data.composing || ai_hint != AiHintState::None {
                            CandidateUiUpdate::Sync {
                                response: data.clone(),
                                caret,
                                ai_hint,
                            }
                        } else {
                            CandidateUiUpdate::Hide
                        });
                        if let Some(ev) = event {
                            self.notify_event(ev);
                        }
                        ServerResponse::ok(
                            req.id,
                            serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                        )
                    }
                }
            }
            "commit_composition" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let data = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    let now = now_ms();
                    active.state.last_active_ms = now;
                    active.clear_ai_transient();
                    active.bump_revision();
                    let data = engine.commit_composition(&mut active.state);
                    if !data.commit.is_empty() {
                        active.record_commit(&data.commit, now);
                    }
                    active.last_response = None;
                    data
                };
                self.notify_ui(CandidateUiUpdate::Hide);
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
            }
            "clear_composition" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let data = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    active.state.last_active_ms = now_ms();
                    active.clear_ai_transient();
                    active.bump_revision();
                    active.last_response = None;
                    engine.clear_composition(&mut active.state)
                };
                self.notify_ui(CandidateUiUpdate::Hide);
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
            }
            "select_candidate" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let idx = req
                    .payload
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let (data, caret) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    let now = now_ms();
                    active.state.last_active_ms = now;
                    let target = active
                        .ai_candidates_override
                        .as_ref()
                        .and_then(|list| list.get(idx))
                        .cloned();
                    active.clear_ai_transient();
                    active.bump_revision();
                    let data = match target {
                        Some(CandidateOverrideTarget::EngineIndex(orig_idx)) => {
                            engine.select_candidate(&mut active.state, orig_idx)
                        }
                        Some(CandidateOverrideTarget::CommitSynthesized(chosen)) => {
                            let mut cleared = engine.clear_composition(&mut active.state);
                            cleared.eaten = true;
                            cleared.commit = chosen;
                            cleared
                        }
                        Some(CandidateOverrideTarget::CommitSnippet(template)) => {
                            let rendered =
                                crate::application::snippets::render_snippet_content(&template);
                            let mut cleared = engine.clear_composition(&mut active.state);
                            cleared.eaten = true;
                            cleared.commit = rendered;
                            cleared
                        }
                        None => engine.select_candidate(&mut active.state, idx),
                    };
                    if !data.commit.is_empty() {
                        active.record_commit(&data.commit, now);
                    }
                    active.last_response = data.composing.then(|| data.clone());
                    (data, active.state.caret_rect)
                };
                self.notify_ui(if data.composing {
                    CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
                        ai_hint: AiHintState::None,
                    }
                } else {
                    CandidateUiUpdate::Hide
                });
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
            }
            "highlight_candidate" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let idx = req
                    .payload
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let (data, caret) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    active.state.last_active_ms = now_ms();
                    let data = if let Some(list) = active.ai_candidates_override.as_ref() {
                        if idx < list.len() {
                            active.ai_highlighted = idx;
                            if let Some(last) = active.last_response.as_mut() {
                                last.highlighted = idx;
                            }
                        }
                        active.last_response.clone().unwrap_or_default()
                    } else {
                        let d = engine.highlight_candidate(&mut active.state, idx);
                        active.last_response = d.composing.then(|| d.clone());
                        d
                    };
                    (data, active.state.caret_rect)
                };
                if data.composing {
                    self.notify_ui(CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
                        ai_hint: AiHintState::None,
                    });
                }
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
            }
            "change_page" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let backward = req
                    .payload
                    .get("backward")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (data, caret) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    active.state.last_active_ms = now_ms();
                    active.clear_ai_transient();
                    active.bump_revision();
                    let data = engine.change_page(&mut active.state, backward);
                    active.last_response = data.composing.then(|| data.clone());
                    (data, active.state.caret_rect)
                };
                if data.composing {
                    self.notify_ui(CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
                        ai_hint: AiHintState::None,
                    });
                }
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
            }
            "set_mode" => {
                let Some(sid) = verify_connection_owns_session(req.session_id, *conn_session_id)
                else {
                    return ServerResponse::err(
                        req.id,
                        ERR_SESSION_NOT_FOUND,
                        "会话不存在或不属于当前连接",
                    );
                };
                let status = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    if let Some(ascii) = req.payload.get("ascii_mode").and_then(Value::as_bool) {
                        active.state.ascii_mode = ascii;
                        if ascii {
                            active.clear_ai_transient();
                            active.clear_recent_committed();
                            active.bump_revision();
                        }
                    }
                    if let Some(full) = req.payload.get("full_shape").and_then(Value::as_bool) {
                        active.state.full_shape = full;
                    }
                    active.state.last_active_ms = now_ms();
                    engine.sync_mode(&mut active.state);
                    ImeStatusPayload {
                        ascii_mode: active.state.ascii_mode,
                        composing: active.state.composing,
                        disabled: active.state.is_protected(),
                        full_shape: active.state.full_shape,
                        schema_id: engine.schema_id().to_string(),
                        schema_name: engine.schema_name().to_string(),
                    }
                };
                if status.ascii_mode {
                    self.notify_ui(CandidateUiUpdate::Hide);
                }
                ServerResponse::ok(req.id, serde_json::json!({ "status": status }))
            }
            other => ServerResponse::err(req.id, ERR_UNKNOWN_OP, format!("未知指令：{other}")),
        }
    }

    fn send_push_to_session<F>(
        &self,
        target_sid: u64,
        require_focused: bool,
        build: F,
    ) -> Result<(), String>
    where
        F: FnOnce(u64) -> ServerPush,
    {
        if !self.is_enabled() {
            return Err("输入法未启用".to_string());
        }
        let tx = {
            let table = self
                .table
                .lock()
                .map_err(|_| "会话锁不可用".to_string())?;
            if require_focused && table.focused_session_id != Some(target_sid) {
                return Err("目标输入法会话已失去焦点".to_string());
            }
            let active = table
                .sessions
                .get(&target_sid)
                .ok_or_else(|| "目标输入法会话已断开".to_string())?;
            if active.push_tx.is_closed() {
                return Err("目标输入法会话连接已关闭".to_string());
            }
            if active.state.is_protected() {
                return Err("目标输入法会话处于密码框或只读受保护态".to_string());
            }
            active.push_tx.clone()
        };
        let push = build(target_sid);
        tx.try_send(push)
            .map_err(|_| "向输入法外壳推送消息失败（连接已断开或队列满）".to_string())
    }
}

impl ImeCommitBridge for SessionManager {
    fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64> {
        if !self.is_enabled() {
            return None;
        }
        let table = self.table.lock().ok()?;
        let sid = table.focused_session_id?;
        let active = table.sessions.get(&sid)?;
        if active.push_tx.is_closed() || active.state.is_protected() {
            return None;
        }
        let hwnd_matches = match foreground_hwnd {
            Some(fg) if fg != 0 && active.state.hwnd != 0 => active.state.hwnd == fg,
            _ => true,
        };
        hwnd_matches.then_some(sid)
    }

    fn is_ime_session_active_for_foreground(
        &self,
        session_id: u64,
        foreground_hwnd: Option<u64>,
    ) -> bool {
        self.active_ime_session_for_foreground(foreground_hwnd) == Some(session_id)
    }

    fn push_voice_composition(&self, session_id: u64, text: &str, cursor: i32) -> Result<(), String> {
        self.send_push_to_session(session_id, true, |sid| {
            ServerPush::set_composition(sid, text, cursor)
        })
    }

    fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String> {
        let res = self.send_push_to_session(session_id, true, |sid| {
            ServerPush::commit_text(sid, text)
        });
        if res.is_ok() && !text.is_empty() {
            if let Ok(mut table) = self.table.lock() {
                if let Some(active) = table.sessions.get_mut(&session_id) {
                    active.record_commit(text, now_ms());
                }
            }
        }
        res
    }

    fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String> {
        // 取消允许在焦点切离后仍清理原会话的残留组合串，但严格只发往原 `session_id`。
        self.send_push_to_session(session_id, false, ServerPush::cancel_composition)
    }
}

/// 判断是否为会改写宿主选区或文档内容的快捷键（Ctrl+A/X/V/Z/Y）。
/// 组合态下命中时先清空输入法组合串再放行给宿主，确保输入框选区/删除与输入法两端同步。
fn is_composition_breaking_shortcut(key: &KeyEventPayload) -> bool {
    let has_ctrl = (key.mask & IBUS_CONTROL_MASK) != 0;
    let has_other_mod = (key.mask & (IBUS_ALT_MASK | IBUS_SUPER_MASK | IBUS_SHIFT_MASK)) != 0;
    has_ctrl
        && !has_other_mod
        && matches!(
            key.keycode,
            0x61 | 0x41 // Ctrl+A
                | 0x78 | 0x58 // Ctrl+X
                | 0x76 | 0x56 // Ctrl+V
                | 0x7a | 0x5a // Ctrl+Z
                | 0x79 | 0x59 // Ctrl+Y
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: u32, sid: u64, op: &str, payload: Value) -> ClientRequest {
        ClientRequest {
            v: PROTOCOL_VERSION,
            kind: "req".to_string(),
            id,
            session_id: sid,
            op: op.to_string(),
            payload,
        }
    }

    #[test]
    fn loopback_composes_commits_and_pushes_voice_text() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, mut rx) = mpsc::channel(8);
        let mut conn_sid = None;

        let start = mgr.handle_request(
            req(
                1,
                0,
                "start_session",
                serde_json::json!({ "app_name": "notepad.exe", "pid": 42, "tid": 1, "hwnd": 1001, "arch": "x64" }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert!(start.ok);
        let sid = start.data["session_id"].as_u64().unwrap();
        assert_eq!(conn_sid, Some(sid));

        let focus = mgr.handle_request(
            req(
                2,
                sid,
                "focus_in",
                serde_json::json!({ "hwnd": 1001, "pid": 42, "tid": 1, "is_password": false }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert!(focus.ok);
        assert_eq!(mgr.active_ime_session_for_foreground(Some(1001)), Some(sid));
        assert_eq!(mgr.active_ime_session_for_foreground(Some(9999)), None);

        let k1 = mgr.handle_request(
            req(3, sid, "key_event", serde_json::json!({ "keycode": b'h' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert!(k1.ok);
        assert_eq!(k1.data["eaten"], true);
        assert_eq!(k1.data["preedit"], "h");

        let k2 = mgr.handle_request(
            req(4, sid, "key_event", serde_json::json!({ "keycode": b'i' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(k2.data["preedit"], "hi");

        let space = mgr.handle_request(
            req(5, sid, "key_event", serde_json::json!({ "keycode": IBUS_SPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(space.data["commit"], "hi");
        assert_eq!(space.data["composing"], false);

        mgr.push_voice_composition(sid, "语音预览", -1).unwrap();
        let p1 = rx.try_recv().unwrap();
        assert_eq!(p1.op, "set_composition");
        assert_eq!(p1.payload["text"], "语音预览");

        mgr.commit_voice_text(sid, "最终润色文本").unwrap();
        let p2 = rx.try_recv().unwrap();
        assert_eq!(p2.op, "commit_text");
        assert_eq!(p2.payload["text"], "最终润色文本");

        mgr.cancel_voice_composition(sid).unwrap();
        let p3 = rx.try_recv().unwrap();
        assert_eq!(p3.op, "cancel_composition");
    }

    #[test]
    fn password_field_blocks_keys_and_voice_push_and_clears_preedit() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, _rx) = mpsc::channel(4);
        let mut conn_sid = None;

        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "browser.exe", "hwnd": 2002 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();

        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 2002, "is_password": false })),
            &tx,
            &mut conn_sid,
        );
        let k1 = mgr.handle_request(
            req(3, sid, "key_event", serde_json::json!({ "keycode": b'a' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(k1.data["composing"], true);

        let pwd_focus = mgr.handle_request(
            req(4, sid, "focus_in", serde_json::json!({ "hwnd": 2002, "is_password": true })),
            &tx,
            &mut conn_sid,
        );
        assert!(pwd_focus.ok);
        assert_eq!(pwd_focus.data["status"]["composing"], false);
        assert_eq!(mgr.focused_session_snapshot().unwrap().preedit, "");

        assert_eq!(mgr.active_ime_session_for_foreground(Some(2002)), None);
        let key = mgr.handle_request(
            req(5, sid, "key_event", serde_json::json!({ "keycode": b'b' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert!(!key.ok);
        assert_eq!(key.code, ERR_PROTECTED_FIELD);
        assert!(mgr.push_voice_composition(sid, "secret", -1).is_err());
    }

    #[test]
    fn cross_connection_session_spoofing_is_rejected() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx_a, _rx_a) = mpsc::channel(4);
        let (tx_b, _rx_b) = mpsc::channel(4);
        let mut conn_a = None;
        let mut conn_b = None;

        let start_a = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "a.exe", "hwnd": 100 })),
            &tx_a,
            &mut conn_a,
        );
        let sid_a = start_a.data["session_id"].as_u64().unwrap();
        let _start_b = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "b.exe", "hwnd": 200 })),
            &tx_b,
            &mut conn_b,
        );

        for (id, op, payload) in [
            (2, "key_event", serde_json::json!({ "keycode": b'a' as u32, "mask": 0 })),
            (3, "focus_in", serde_json::json!({ "hwnd": 100 })),
            (4, "focus_out", serde_json::json!({ "hwnd": 100 })),
            (5, "set_mode", serde_json::json!({ "ascii_mode": true })),
            (6, "end_session", serde_json::json!({})),
        ] {
            let resp = mgr.handle_request(req(id, sid_a, op, payload), &tx_b, &mut conn_b);
            assert!(!resp.ok, "op {op} should reject cross-connection session spoofing");
            assert_eq!(resp.code, ERR_SESSION_NOT_FOUND);
        }
        assert_eq!(mgr.active_session_count(), 2);
    }

    #[test]
    fn start_session_replacement_clears_previous_focus() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, _rx) = mpsc::channel(4);
        let mut conn_sid = None;

        let s1 = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "a.exe", "hwnd": 100 })),
            &tx,
            &mut conn_sid,
        );
        let sid1 = s1.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid1, "focus_in", serde_json::json!({ "hwnd": 100 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(mgr.focused_session_snapshot().unwrap().session_id, sid1);

        let s2 = mgr.handle_request(
            req(3, 0, "start_session", serde_json::json!({ "app_name": "a.exe", "hwnd": 100 })),
            &tx,
            &mut conn_sid,
        );
        assert!(s2.ok);
        assert!(mgr.focused_session_snapshot().is_none());
        assert_eq!(mgr.active_session_count(), 1);
    }

    #[test]
    fn prune_removes_closed_or_stale_sessions() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, rx) = mpsc::channel(4);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "test.exe" })),
            &tx,
            &mut conn_sid,
        );
        assert!(start.ok);
        assert_eq!(mgr.active_session_count(), 1);
        drop(rx);
        assert_eq!(mgr.prune_stale_sessions(DEFAULT_STALE_SESSION_MS), 1);
        assert_eq!(mgr.active_session_count(), 0);
    }

    #[test]
    fn voice_push_bound_to_session_never_affects_newly_focused_session() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx1, mut rx1) = mpsc::channel(8);
        let (tx2, mut rx2) = mpsc::channel(8);
        let mut conn1 = None;
        let mut conn2 = None;

        let s1 = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "a.exe", "hwnd": 100 })),
            &tx1,
            &mut conn1,
        );
        let sid1 = s1.data["session_id"].as_u64().unwrap();
        let s2 = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "b.exe", "hwnd": 200 })),
            &tx2,
            &mut conn2,
        );
        let sid2 = s2.data["session_id"].as_u64().unwrap();

        mgr.handle_request(
            req(2, sid1, "focus_in", serde_json::json!({ "hwnd": 100 })),
            &tx1,
            &mut conn1,
        );
        assert_eq!(mgr.active_ime_session_for_foreground(Some(100)), Some(sid1));

        // 焦点切到会话 2（用户在新窗口手动打字或开始新听写）
        mgr.handle_request(
            req(2, sid2, "focus_in", serde_json::json!({ "hwnd": 200 })),
            &tx2,
            &mut conn2,
        );
        // 绑定到 sid1 的预览/提交被拒绝，且绝不会落到 sid2。
        assert!(mgr.push_voice_composition(sid1, "旧预览", -1).is_err());
        assert!(mgr.commit_voice_text(sid1, "旧文本").is_err());
        assert!(rx2.try_recv().is_err());

        // 绑定到 sid1 的取消只发往 sid1，绝不误清 sid2 的组合串。
        mgr.cancel_voice_composition(sid1).unwrap();
        assert_eq!(rx1.try_recv().unwrap().op, "cancel_composition");
        assert!(rx2.try_recv().is_err());
    }

    #[test]
    fn tab_passes_through_without_completion_and_commits_ghost_when_visible() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;

        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "notepad.exe", "hwnd": 300 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 300, "is_password": false })),
            &tx,
            &mut conn_sid,
        );

        // 1. 无续写可见时：Tab 100% 放行（eaten == false）。
        let tab_free = mgr.handle_request(
            req(3, sid, "key_event", serde_json::json!({ "keycode": IBUS_TAB, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert!(tab_free.ok);
        assert_eq!(tab_free.data["eaten"], false);
        assert_eq!(tab_free.data["commit"], "");

        let rev = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;

        // 2. 过期版本续写回填被拒绝。
        assert!(!mgr.apply_ai_completion(sid, rev.wrapping_sub(1), "过期文本".into()));

        // 3. 当前版本续写回填成功；按 Tab 直接原生 Commit 续写文本。
        assert!(mgr.apply_ai_completion(sid, rev, "一起确认细节".into()));
        let tab_commit = mgr.handle_request(
            req(4, sid, "key_event", serde_json::json!({ "keycode": IBUS_TAB, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(tab_commit.data["eaten"], true);
        assert_eq!(tab_commit.data["commit"], "一起确认细节");

        // 4. 采纳后再按 Tab 恢复 100% 放行。
        let tab_after = mgr.handle_request(
            req(5, sid, "key_event", serde_json::json!({ "keycode": IBUS_TAB, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(tab_after.data["eaten"], false);

        // 5. 有续写可见时按普通字母键：静默取消续写并正常进入拼音组合。
        let rev2 = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;
        assert!(mgr.apply_ai_completion(sid, rev2, "取消我".into()));
        let letter = mgr.handle_request(
            req(6, sid, "key_event", serde_json::json!({ "keycode": b'a' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(letter.data["eaten"], true);
        assert_eq!(letter.data["preedit"], "a");
        assert_eq!(letter.data["commit"], "");

        // 6. 清空组合后再次展示续写，按 Esc 静默取消。
        mgr.handle_request(req(7, sid, "clear_composition", serde_json::json!({})), &tx, &mut conn_sid);
        let rev3 = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;
        assert!(mgr.apply_ai_completion(sid, rev3, "按Esc取消".into()));
        let esc = mgr.handle_request(
            req(8, sid, "key_event", serde_json::json!({ "keycode": IBUS_ESCAPE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(esc.data["eaten"], true);
        assert_eq!(esc.data["commit"], "");
    }

    #[test]
    fn ai_rerank_overlay_commits_reordered_candidate_and_rejects_stale_revision() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;

        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "notepad.exe", "hwnd": 400 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 400 })),
            &tx,
            &mut conn_sid,
        );
        for (i, ch) in "hi".bytes().enumerate() {
            mgr.handle_request(
                req(3 + i as u32, sid, "key_event", serde_json::json!({ "keycode": ch as u32, "mask": 0 })),
                &tx,
                &mut conn_sid,
            );
        }

        let rev = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;
        let reranked = RerankResult {
            response: KeyResponseData {
                eaten: true,
                preedit: "hi".into(),
                cursor: 2,
                composing: true,
                candidates: vec![
                    CandidatePayload {
                        text: "[说吧]hi".into(),
                        comment: "语义".into(),
                        label: "1".into(),
                        source: CandidateSource::AiReranked,
                    },
                    CandidatePayload {
                        text: "hi".into(),
                        comment: String::new(),
                        label: "2".into(),
                        source: CandidateSource::Normal,
                    },
                ],
                highlighted: 0,
                page: 0,
                is_last_page: true,
                ..Default::default()
            },
            targets: vec![
                CandidateOverrideTarget::EngineIndex(1),
                CandidateOverrideTarget::EngineIndex(0),
            ],
        };

        assert!(!mgr.apply_ai_rerank(sid, rev.wrapping_sub(1), reranked.clone()));
        assert!(mgr.apply_ai_rerank(sid, rev, reranked));

        // 按空格必须通过原索引 orig_idx=1 委托引擎上屏 "[说吧]hi"，而不是原首位 "hi"。
        let space = mgr.handle_request(
            req(10, sid, "key_event", serde_json::json!({ "keycode": IBUS_SPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(space.data["commit"], "[说吧]hi");
        assert_eq!(space.data["composing"], false);
    }

    #[test]
    fn rerank_selection_delegates_to_engine_preserving_remaining_preedit() {
        /// 模拟长句多词拼音引擎：输入 "woxiangqu"，第 1 候选(idx=1)为前缀词 "我想"，
        /// 选中 idx=1 后仅消费前 7 字母，保留剩余拼音 "qu" 继续组合（绝不清空整串）。
        struct PartialSelectEngine {
            selected_indices: Mutex<Vec<usize>>,
        }
        impl ImeEngine for PartialSelectEngine {
            fn schema_id(&self) -> String { "mock".into() }
            fn schema_name(&self) -> String { "Mock".into() }
            fn process_key(
                &self,
                session: &mut ImeSessionState,
                key: KeyEventPayload,
                _: bool,
                _: &str,
            ) -> KeyResponseData {
                if (0x61..=0x7A).contains(&key.keycode) {
                    session.preedit.push(key.keycode as u8 as char);
                    session.composing = true;
                }
                KeyResponseData {
                    eaten: true,
                    preedit: session.preedit.clone(),
                    cursor: session.preedit.len() as i32,
                    composing: session.composing,
                    candidates: vec![
                        CandidatePayload {
                            text: "我香去".into(),
                            label: "1".into(),
                            ..Default::default()
                        },
                        CandidatePayload {
                            text: "我想".into(),
                            label: "2".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }
            }
            fn commit_composition(&self, s: &mut ImeSessionState) -> KeyResponseData {
                self.clear_composition(s)
            }
            fn clear_composition(&self, s: &mut ImeSessionState) -> KeyResponseData {
                s.preedit.clear();
                s.composing = false;
                KeyResponseData { eaten: true, ..Default::default() }
            }
            fn select_candidate(
                &self,
                session: &mut ImeSessionState,
                index: usize,
            ) -> KeyResponseData {
                self.selected_indices.lock().unwrap().push(index);
                if index == 1 && session.preedit == "woxiangqu" {
                    // 选中前缀词“我想”，保留剩余拼音 "qu" 继续处于组合态。
                    session.preedit = "我想qu".into();
                    session.composing = true;
                    KeyResponseData {
                        eaten: true,
                        preedit: session.preedit.clone(),
                        cursor: session.preedit.chars().count() as i32,
                        composing: true,
                        candidates: vec![CandidatePayload {
                            text: "去".into(),
                            label: "1".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }
                } else {
                    self.clear_composition(session)
                }
            }
            fn highlight_candidate(&self, _: &mut ImeSessionState, _: usize) -> KeyResponseData {
                KeyResponseData::default()
            }
            fn change_page(&self, _: &mut ImeSessionState, _: bool) -> KeyResponseData {
                KeyResponseData::default()
            }
        }

        let mock = Arc::new(PartialSelectEngine {
            selected_indices: Mutex::new(Vec::new()),
        });
        let mgr = SessionManager::default();
        mgr.set_engine(mock.clone());
        mgr.set_enabled(true);
        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;

        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "notepad.exe", "hwnd": 401 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 401 })),
            &tx,
            &mut conn_sid,
        );
        for (i, ch) in "woxiangqu".bytes().enumerate() {
            mgr.handle_request(
                req(3 + i as u32, sid, "key_event", serde_json::json!({ "keycode": ch as u32, "mask": 0 })),
                &tx,
                &mut conn_sid,
            );
        }
        let rev = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;
        let reranked = RerankResult {
            response: KeyResponseData {
                eaten: true,
                preedit: "woxiangqu".into(),
                cursor: 9,
                composing: true,
                candidates: vec![
                    CandidatePayload {
                        text: "我想".into(),
                        label: "1".into(),
                        source: CandidateSource::AiReranked,
                        ..Default::default()
                    },
                    CandidatePayload {
                        text: "我香去".into(),
                        label: "2".into(),
                        ..Default::default()
                    },
                ],
                highlighted: 0,
                ..Default::default()
            },
            targets: vec![
                CandidateOverrideTarget::EngineIndex(1),
                CandidateOverrideTarget::EngineIndex(0),
            ],
        };
        assert!(mgr.apply_ai_rerank(sid, rev, reranked));

        // 空格选中重排首位（orig_idx=1）：必须调用 engine.select_candidate(1) 且保留剩余拼音 "qu"。
        let space = mgr.handle_request(
            req(20, sid, "key_event", serde_json::json!({ "keycode": IBUS_SPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(*mock.selected_indices.lock().unwrap(), vec![1]);
        assert_eq!(space.data["composing"], true);
        assert_eq!(space.data["preedit"], "我想qu");
        assert_eq!(space.data["commit"], "");
    }

    #[test]
    fn shift_tab_never_commits_completion_and_non_composing_ctrl_enter_passes_through() {
        let mgr = SessionManager::default();
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_completion_enabled = true;
        settings.ai_correction_enabled = true;
        mgr.set_settings(settings);
        mgr.set_enabled(true);

        let corr_fired = Arc::new(AtomicBool::new(false));
        let corr_fired_ref = Arc::clone(&corr_fired);
        mgr.set_event_observer(Some(Arc::new(move |ev| {
            if matches!(ev, SessionEvent::CorrectionRequested { .. }) {
                corr_fired_ref.store(true, Ordering::SeqCst);
            }
        })));

        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "wechat.exe", "hwnd": 501 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 501, "is_password": false })),
            &tx,
            &mut conn_sid,
        );

        // 1. 续写可见时按 Shift+Tab：不得提交续写，静默取消并 100% 放行 Shift+Tab。
        let rev = mgr.table.lock().unwrap().sessions.get(&sid).unwrap().key_revision;
        assert!(mgr.apply_ai_completion(sid, rev, "不要误上屏".into()));
        let shift_tab = mgr.handle_request(
            req(
                3,
                sid,
                "key_event",
                serde_json::json!({ "keycode": IBUS_TAB, "mask": IBUS_SHIFT_MASK }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(shift_tab.data["eaten"], false);
        assert_eq!(shift_tab.data["commit"], "");
        assert!(mgr
            .table
            .lock()
            .unwrap()
            .sessions
            .get(&sid)
            .unwrap()
            .active_completion
            .is_none());

        // 2. 非组合态即使已有上屏前文，按 Ctrl+Enter 也必须 100% 放行不劫持聊天发送键。
        {
            let mut table = mgr.table.lock().unwrap();
            table
                .sessions
                .get_mut(&sid)
                .unwrap()
                .record_commit("今天下午开会", now_ms());
        }
        let ctrl_enter = mgr.handle_request(
            req(
                4,
                sid,
                "key_event",
                serde_json::json!({ "keycode": IBUS_RETURN, "mask": IBUS_CONTROL_MASK }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(ctrl_enter.data["eaten"], false);
        assert_eq!(ctrl_enter.data["commit"], "");
        assert!(!corr_fired.load(Ordering::SeqCst));
    }

    #[test]
    fn ctrl_enter_triggers_correction_pending_and_ready_commit_but_skips_password() {
        let mut mgr = SessionManager { correction_ready: || false, ..Default::default() };
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_correction_enabled = true;
        mgr.set_settings(settings);
        mgr.set_enabled(true);

        let ui_hints: Arc<Mutex<Vec<AiHintState>>> = Arc::new(Mutex::new(Vec::new()));
        let ui_hints_ref = Arc::clone(&ui_hints);
        mgr.set_candidate_observer(Some(Arc::new(move |u| {
            if let CandidateUiUpdate::Sync { ai_hint, .. } = u {
                ui_hints_ref.lock().unwrap().push(ai_hint);
            }
        })));

        let triggered: Arc<Mutex<Option<(u64, CorrectionInput)>>> = Arc::new(Mutex::new(None));
        let triggered_ref = Arc::clone(&triggered);
        mgr.set_event_observer(Some(Arc::new(move |ev| {
            if let SessionEvent::CorrectionRequested {
                key_revision,
                input,
                ..
            } = ev
            {
                *triggered_ref.lock().unwrap() = Some((key_revision, input));
            }
        })));

        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "notepad.exe", "hwnd": 500 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 500, "is_password": false })),
            &tx,
            &mut conn_sid,
        );
        for (i, ch) in "woxang".bytes().enumerate() {
            mgr.handle_request(
                req(3 + i as u32, sid, "key_event", serde_json::json!({ "keycode": ch as u32, "mask": 0 })),
                &tx,
                &mut conn_sid,
            );
        }

        let unavailable = mgr.handle_request(
            req(19, sid, "key_event", serde_json::json!({ "keycode": IBUS_RETURN, "mask": IBUS_CONTROL_MASK })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(unavailable.data["eaten"], false);
        assert!(triggered.lock().unwrap().is_none());
        mgr.correction_ready = || true;

        // Ctrl+Enter 触发纠错：立即返回且 UI 收到 CorrectionPending。
        let ctrl_enter = mgr.handle_request(
            req(
                20,
                sid,
                "key_event",
                serde_json::json!({ "keycode": IBUS_RETURN, "mask": IBUS_CONTROL_MASK }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(ctrl_enter.data["eaten"], true);
        let (corr_rev, corr_input) = triggered.lock().unwrap().take().expect("应发出纠错事件");
        assert_eq!(corr_input.preedit, "woxang");
        assert!(ui_hints.lock().unwrap().contains(&AiHintState::CorrectionPending));

        // 后台纠错返回后注入首位候选并呈现 CorrectionReady，按空格上屏纠错整句。
        assert!(mgr.apply_ai_correction(sid, corr_rev, Some("我想".into())));
        assert!(ui_hints
            .lock()
            .unwrap()
            .contains(&AiHintState::CorrectionReady {
                suggestion: "我想".into()
            }));
        let space = mgr.handle_request(
            req(21, sid, "key_event", serde_json::json!({ "keycode": IBUS_SPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(space.data["commit"], "我想");
    }

    #[test]
    fn surrounding_before_caret_feeds_context_and_nav_keys_suppress_rerank() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);

        let last_event: Arc<Mutex<Option<(String, bool)>>> = Arc::new(Mutex::new(None));
        let last_event_ref = Arc::clone(&last_event);
        mgr.set_event_observer(Some(Arc::new(move |ev| {
            if let SessionEvent::KeyActivity {
                recent_committed,
                suppress_rerank,
                ..
            } = ev
            {
                *last_event_ref.lock().unwrap() = Some((recent_committed, suppress_rerank));
            }
        })));

        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "app.exe", "hwnd": 700 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 700, "is_password": false })),
            &tx,
            &mut conn_sid,
        );
        // 模拟 TSF 携带嵌入式图片占位符与多行历史的光标前真实上文
        mgr.handle_request(
            req(
                3,
                sid,
                "update_input_pos",
                serde_json::json!({
                    "left": 100, "top": 200, "right": 102, "bottom": 220, "hwnd": 700,
                    "before_caret": "上一行内容\n\u{FFFC}那你说这个有可能通过微调"
                }),
            ),
            &tx,
            &mut conn_sid,
        );

        mgr.handle_request(
            req(4, sid, "key_event", serde_json::json!({ "keycode": b'b' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(
            last_event.lock().unwrap().as_ref(),
            Some(&("那你说这个有可能通过微调".to_string(), false))
        );

        // 组合态按右方向键：必须标记 suppress_rerank = true，防止异步重排把高亮闪回首位。
        mgr.handle_request(
            req(5, sid, "key_event", serde_json::json!({ "keycode": IBUS_RIGHT, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(
            last_event.lock().unwrap().as_ref(),
            Some(&("那你说这个有可能通过微调".to_string(), true))
        );
    }

    #[test]
    fn ctrl_a_clears_composition_and_passes_through_for_backspace() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        let ui_updates: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let ui_ref = Arc::clone(&ui_updates);
        mgr.set_candidate_observer(Some(Arc::new(move |u| {
            ui_ref.lock().unwrap().push(matches!(u, CandidateUiUpdate::Hide));
        })));

        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "app.exe", "hwnd": 701 })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "hwnd": 701, "is_password": false })),
            &tx,
            &mut conn_sid,
        );

        for (i, ch) in "nihao".bytes().enumerate() {
            let r = mgr.handle_request(
                req(3 + i as u32, sid, "key_event", serde_json::json!({ "keycode": ch as u32, "mask": 0 })),
                &tx,
                &mut conn_sid,
            );
            assert_eq!(r.data["composing"], true);
        }

        // 组合态下按 Ctrl+A：清空输入法组合串、隐藏候选栏，并放行（eaten = false）给宿主执行全选。
        let ctrl_a = mgr.handle_request(
            req(
                10,
                sid,
                "key_event",
                serde_json::json!({ "keycode": b'a' as u32, "mask": IBUS_CONTROL_MASK }),
            ),
            &tx,
            &mut conn_sid,
        );
        assert!(ctrl_a.ok);
        assert_eq!(ctrl_a.data["eaten"], false);
        assert_eq!(ctrl_a.data["composing"], false);
        assert_eq!(ctrl_a.data["preedit"], "");
        assert_eq!(ctrl_a.data["status"]["composing"], false);
        assert_eq!(ui_updates.lock().unwrap().last().copied(), Some(true));

        // 紧接着按 Backspace：组合态已清空，必须放行给宿主删除全选内容而非被输入法吞掉。
        let bs = mgr.handle_request(
            req(11, sid, "key_event", serde_json::json!({ "keycode": IBUS_BACKSPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(bs.data["eaten"], false);
        assert_eq!(bs.data["composing"], false);
    }

    #[test]
    fn ime_snippets_preserve_the_last_candidate_on_a_full_page() {
        let snippets = (1..=3).map(|i| ImeSnippetEntry {
            trigger: String::new(),
            shortcut_code: format!("cs{i}"),
            trigger_pinyins: vec![],
            trigger_initials: vec![],
            content: format!("示例短语{i}"),
        }).collect::<Vec<_>>();
        for count in [7, 9] {
            let mut response = KeyResponseData {
                composing: true,
                preedit: "cs".into(),
                candidates: (0..count).map(|i| CandidatePayload {
                    text: format!("候选{i}"), ..Default::default()
                }).collect(),
                ..Default::default()
            };
            let targets = apply_snippet_candidates_to_response(&mut response, &snippets).unwrap();
            assert_eq!(targets.len(), 10);
            assert!(matches!(targets[9], CandidateOverrideTarget::EngineIndex(i) if i == count - 1));
            assert_eq!(response.candidates[9].label, "0");
        }
    }

    #[test]
    fn ime_snippet_exact_code_places_first_and_commits_full_content() {
        let mgr = SessionManager::default();
        mgr.set_enabled(true);
        mgr.set_snippets(vec![
            ImeSnippetEntry {
                trigger: "我的邮箱".into(),
                shortcut_code: "yx".into(),
                trigger_pinyins: vec!["wodeyouxiang".into()],
                trigger_initials: vec!["wdyx".into()],
                content: "user@example.com\n第二行".into(),
            },
            ImeSnippetEntry {
                trigger: "公司地址".into(),
                shortcut_code: "gsdz".into(),
                trigger_pinyins: vec!["gongsidizhi".into()],
                trigger_initials: vec!["gsdz".into()],
                content: "北京市海淀区中关村大街 1 号".into(),
            },
        ]);

        let (tx, _rx) = mpsc::channel(8);
        let mut conn_sid = None;
        let start = mgr.handle_request(
            req(1, 0, "start_session", serde_json::json!({ "app_name": "notepad.exe" })),
            &tx,
            &mut conn_sid,
        );
        let sid = start.data["session_id"].as_u64().unwrap();
        let _ = mgr.handle_request(
            req(2, sid, "focus_in", serde_json::json!({ "is_password": false })),
            &tx,
            &mut conn_sid,
        );

        // 1. 敲精确自定义短码 "yx"：第 1 位即短语预览，按空格提交完整多行正文
        let _ = mgr.handle_request(
            req(3, sid, "key_event", serde_json::json!({ "keycode": b'y' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        let r_yx = mgr.handle_request(
            req(4, sid, "key_event", serde_json::json!({ "keycode": b'x' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(r_yx.data["candidates"][0]["comment"], "短语·我的邮箱");
        let commit_yx = mgr.handle_request(
            req(5, sid, "key_event", serde_json::json!({ "keycode": IBUS_SPACE, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(commit_yx.data["commit"], "user@example.com\n第二行");
        assert_eq!(commit_yx.data["composing"], false);

        // 2. 敲触发词简拼 "wdyx"：保留第 1 位原有候选，第 2 位出现短语，按 2 提交
        let mut last = ServerResponse::ok(0, serde_json::json!({}));
        for (i, ch) in "wdyx".bytes().enumerate() {
            last = mgr.handle_request(
                req(10 + i as u32, sid, "key_event", serde_json::json!({ "keycode": ch as u32, "mask": 0 })),
                &tx,
                &mut conn_sid,
            );
        }
        assert_eq!(last.data["candidates"][1]["comment"], "短语·我的邮箱");
        let pick2 = mgr.handle_request(
            req(20, sid, "key_event", serde_json::json!({ "keycode": b'2' as u32, "mask": 0 })),
            &tx,
            &mut conn_sid,
        );
        assert_eq!(pick2.data["commit"], "user@example.com\n第二行");
    }
}
