use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::mpsc;

use crate::ime::protocol::{
    CandidatePayload, CandidateSource, ClientRequest, FocusInPayload, FocusOutPayload,
    ImeConfigPayload, ImeStatusPayload, InputRect, KeyEventPayload, KeyResponseData, ServerPush,
    ServerResponse, StartSessionPayload, UpdateInputPosPayload, ERR_IME_DISABLED, ERR_INTERNAL,
    ERR_INVALID_FRAME, ERR_PROTECTED_FIELD, ERR_SESSION_NOT_FOUND, ERR_UNKNOWN_OP,
    ERR_UNSUPPORTED_VERSION, PROTOCOL_VERSION,
};

const IBUS_SPACE: u32 = 0x0020;
const IBUS_BACKSPACE: u32 = 0xFF08;
const IBUS_RETURN: u32 = 0xFF0D;
const IBUS_KP_ENTER: u32 = 0xFF8D;
const IBUS_ESCAPE: u32 = 0xFF1B;
const IBUS_SHIFT_L: u32 = 0xFFE1;
const IBUS_SHIFT_R: u32 = 0xFFE2;

const IBUS_SHIFT_MASK: u32 = 1 << 0;
const IBUS_CONTROL_MASK: u32 = 1 << 2;
const IBUS_ALT_MASK: u32 = 1 << 3;
const IBUS_SUPER_MASK: u32 = 1 << 10;
const IBUS_RELEASE_MASK: u32 = 1 << 14;

const DEFAULT_STALE_SESSION_MS: u64 = 30 * 60 * 1000;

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
    },
    MoveCaret(InputRect),
    Hide,
}

pub(crate) type CandidateUiObserver = Arc<dyn Fn(CandidateUiUpdate) + Send + Sync>;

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

struct ActiveSession {
    state: ImeSessionState,
    push_tx: mpsc::Sender<ServerPush>,
}

#[derive(Default)]
struct SessionTable {
    sessions: HashMap<u64, ActiveSession>,
    focused_session_id: Option<u64>,
}

/// 统一管理多宿主应用 TSF 会话、焦点追踪与语音主动推送通道。
pub(crate) struct SessionManager {
    table: Mutex<SessionTable>,
    next_session_id: AtomicU64,
    enabled: AtomicBool,
    shift_toggle_en: AtomicBool,
    engine: Mutex<Arc<dyn ImeEngine>>,
    ui_observer: Mutex<Option<CandidateUiObserver>>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self {
            table: Mutex::new(SessionTable::default()),
            next_session_id: AtomicU64::new(1),
            enabled: AtomicBool::new(false),
            shift_toggle_en: AtomicBool::new(true),
            engine: Mutex::new(Arc::new(LoopbackEngine::default())),
            ui_observer: Mutex::new(None),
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

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub(crate) fn set_shift_toggle_en(&self, value: bool) {
        self.shift_toggle_en.store(value, Ordering::Release);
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

    fn notify_ui(&self, update: CandidateUiUpdate) {
        let observer = self.ui_observer.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = observer {
            cb(update);
        }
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
            active.state.last_active_ms = now_ms();
            let resp = match action {
                CandidateAction::SelectCandidate(idx) => {
                    engine.select_candidate(&mut active.state, idx)
                }
                CandidateAction::HoverCandidate(idx) => {
                    engine.highlight_candidate(&mut active.state, idx)
                }
                CandidateAction::PrevPage => engine.change_page(&mut active.state, true),
                CandidateAction::NextPage => engine.change_page(&mut active.state, false),
            };
            Some((sid, active.push_tx.clone(), active.state.caret_rect, resp))
        };

        if let Some((sid, push_tx, caret, resp)) = outcome {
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
                    response: resp,
                    caret,
                });
            } else {
                if resp.commit.is_empty() && matches!(action, CandidateAction::SelectCandidate(_)) {
                    let _ = push_tx.try_send(ServerPush::cancel_composition(sid));
                }
                self.notify_ui(CandidateUiUpdate::Hide);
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
                        ActiveSession {
                            state,
                            push_tx: push_tx.clone(),
                        },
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
                let (status, entered_protected) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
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
                    if protected {
                        active.state.preedit.clear();
                        active.state.composing = false;
                    }
                    let status = ImeStatusPayload {
                        ascii_mode: active.state.ascii_mode,
                        composing: active.state.composing,
                        disabled: protected,
                        full_shape: active.state.full_shape,
                        schema_id: engine.schema_id().to_string(),
                        schema_name: engine.schema_name().to_string(),
                    };
                    table.focused_session_id = Some(sid);
                    (status, protected)
                };
                if entered_protected {
                    engine.on_session_removed(sid);
                    self.notify_ui(CandidateUiUpdate::Hide);
                }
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
                        active.state.last_active_ms = now_ms();
                        (is_focused && active.state.composing).then_some(rect)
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
                let (data, caret) = {
                    let Ok(mut table) = self.table.lock() else {
                        return ServerResponse::err(req.id, ERR_INTERNAL, "会话锁不可用");
                    };
                    let Some(active) = table.sessions.get_mut(&sid) else {
                        return ServerResponse::err(req.id, ERR_SESSION_NOT_FOUND, "会话不存在");
                    };
                    active.state.last_active_ms = now_ms();
                    if active.state.is_protected() {
                        return ServerResponse::err(
                            req.id,
                            ERR_PROTECTED_FIELD,
                            "密码框或只读字段禁止处理按键",
                        );
                    }
                    let data = engine.process_key(&mut active.state, payload, shift_toggle);
                    (data, active.state.caret_rect)
                };
                self.notify_ui(if data.composing {
                    CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
                    }
                } else {
                    CandidateUiUpdate::Hide
                });
                ServerResponse::ok(
                    req.id,
                    serde_json::to_value(data).unwrap_or(Value::Object(Default::default())),
                )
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
                    active.state.last_active_ms = now_ms();
                    engine.commit_composition(&mut active.state)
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
                    active.state.last_active_ms = now_ms();
                    let data = engine.select_candidate(&mut active.state, idx);
                    (data, active.state.caret_rect)
                };
                self.notify_ui(if data.composing {
                    CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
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
                    let data = engine.highlight_candidate(&mut active.state, idx);
                    (data, active.state.caret_rect)
                };
                if data.composing {
                    self.notify_ui(CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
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
                    let data = engine.change_page(&mut active.state, backward);
                    (data, active.state.caret_rect)
                };
                if data.composing {
                    self.notify_ui(CandidateUiUpdate::Sync {
                        response: data.clone(),
                        caret,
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
        self.send_push_to_session(session_id, true, |sid| ServerPush::commit_text(sid, text))
    }

    fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String> {
        // 取消允许在焦点切离后仍清理原会话的残留组合串，但严格只发往原 `session_id`。
        self.send_push_to_session(session_id, false, ServerPush::cancel_composition)
    }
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
}
