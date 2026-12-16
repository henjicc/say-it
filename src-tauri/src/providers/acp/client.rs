//! ACP v1 stdio JSON-RPC 2.0 双向连接实现。

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

use super::presets::{augmented_path_entries, ResolvedLaunch};
use super::protocol::{
    build_initialize_params, build_permission_response, parse_initialize_result,
    parse_permission_request, parse_session_update, AcpStreamEvent, ParsedInit,
    ParsedPermissionRequest,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const INIT_TIMEOUT: Duration = Duration::from_secs(30);
const STDERR_HISTORY_LINES: usize = 20;

pub enum IncomingTurnEvent {
    Stream(AcpStreamEvent),
    Permission {
        request: ParsedPermissionRequest,
        reply: oneshot::Sender<Value>,
    },
}

struct ActiveTurnSink {
    session_id: String,
    tx: mpsc::UnboundedSender<IncomingTurnEvent>,
}

struct PendingState {
    closed: bool,
    map: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
}

pub struct AcpConnection {
    stdin: Arc<AsyncMutex<Option<ChildStdin>>>,
    child: Arc<AsyncMutex<Child>>,
    child_pid: Option<u32>,
    next_id: AtomicU64,
    pending: Arc<StdMutex<PendingState>>,
    active_turn: Arc<StdMutex<Option<ActiveTurnSink>>>,
    stderr_lines: Arc<StdMutex<VecDeque<String>>>,
    reader_handles: StdMutex<Vec<JoinHandle<()>>>,
    alive: Arc<AtomicBool>,
    init: ParsedInit,
}

impl AcpConnection {
    pub async fn spawn(launch: &ResolvedLaunch, cwd: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(&launch.program);
        cmd.args(&launch.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Ok(joined) = std::env::join_paths(augmented_path_entries()) {
            cmd.env("PATH", joined);
        }
        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        {
            // 独立进程组，便于销毁时一并清理 npx 等包装器派生的孙进程。
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|error| {
            format!(
                "启动 ACP Agent（{}）失败：{error}",
                launch.program.display()
            )
        })?;
        let child_pid = child.id();

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ACP Agent 缺少标准输入管道".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ACP Agent 缺少标准输出管道".to_string())?;
        let stderr = child.stderr.take();

        let stdin = Arc::new(AsyncMutex::new(Some(stdin)));
        let child = Arc::new(AsyncMutex::new(child));
        let pending = Arc::new(StdMutex::new(PendingState {
            closed: false,
            map: HashMap::new(),
        }));
        let active_turn: Arc<StdMutex<Option<ActiveTurnSink>>> = Arc::new(StdMutex::new(None));
        let stderr_lines: Arc<StdMutex<VecDeque<String>>> =
            Arc::new(StdMutex::new(VecDeque::with_capacity(STDERR_HISTORY_LINES)));
        let alive = Arc::new(AtomicBool::new(true));
        let mut handles = Vec::with_capacity(2);

        if let Some(stderr) = stderr {
            let stderr_buf = stderr_lines.clone();
            handles.push(tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(mut guard) = stderr_buf.lock() {
                        if guard.len() >= STDERR_HISTORY_LINES {
                            guard.pop_front();
                        }
                        guard.push_back(trimmed.chars().take(400).collect());
                    }
                }
            }));
        }

        // stdout 读循环：仅持弱引用 stdin，避免连接关闭后管道强引用闭环。
        {
            let stdin_weak = Arc::downgrade(&stdin);
            let pending_state = pending.clone();
            let turn_slot = active_turn.clone();
            let stderr_buf = stderr_lines.clone();
            let alive_flag = alive.clone();
            handles.push(tokio::spawn(async move {
                let mut reader = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };

                    let has_method = msg.get("method").and_then(Value::as_str).is_some();
                    let has_id = msg.get("id").is_some_and(|v| !v.is_null());

                    if !has_method && has_id {
                        if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                            let tx = pending_state
                                .lock()
                                .ok()
                                .and_then(|mut st| st.map.remove(&id));
                            if let Some(tx) = tx {
                                if let Some(err) = msg.get("error") {
                                    let _ = tx.send(Err(format_rpc_error(err)));
                                } else {
                                    let _ = tx.send(Ok(
                                        msg.get("result").cloned().unwrap_or(Value::Null),
                                    ));
                                }
                            }
                        }
                    } else if has_method && !has_id {
                        if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                            let params = msg.get("params").unwrap_or(&Value::Null);
                            let sid = params
                                .get("sessionId")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if let Some(ev) = parse_session_update(params) {
                                if let Ok(guard) = turn_slot.lock() {
                                    if let Some(sink) = guard.as_ref() {
                                        if sink.session_id.is_empty() || sink.session_id == sid {
                                            let _ = sink.tx.send(IncomingTurnEvent::Stream(ev));
                                        }
                                    }
                                }
                            }
                        }
                    } else if has_method && has_id {
                        let req_id = msg.get("id").cloned().unwrap_or(Value::Null);
                        let method = msg
                            .get("method")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        let Some(stdin_writer) = stdin_weak.upgrade() else {
                            break;
                        };

                        if method == "session/request_permission" {
                            let parsed = parse_permission_request(&params);
                            let maybe_tx = turn_slot.lock().ok().and_then(|guard| {
                                guard
                                    .as_ref()
                                    .filter(|sink| {
                                        sink.session_id.is_empty()
                                            || sink.session_id == parsed.session_id
                                    })
                                    .map(|sink| sink.tx.clone())
                            });
                            tokio::spawn(async move {
                                let result_val = if let Some(turn_tx) = maybe_tx {
                                    let (reply_tx, reply_rx) = oneshot::channel();
                                    let fallback_opts = parsed.options.clone();
                                    if turn_tx
                                        .send(IncomingTurnEvent::Permission {
                                            request: parsed,
                                            reply: reply_tx,
                                        })
                                        .is_ok()
                                    {
                                        reply_rx.await.unwrap_or_else(|_| {
                                            build_permission_response(&fallback_opts, false, true)
                                        })
                                    } else {
                                        build_permission_response(&fallback_opts, false, true)
                                    }
                                } else {
                                    build_permission_response(&parsed.options, false, false)
                                };
                                let _ = write_json_line(
                                    &stdin_writer,
                                    &json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "result": result_val,
                                    }),
                                )
                                .await;
                            });
                        } else {
                            tokio::spawn(async move {
                                let _ = write_json_line(
                                    &stdin_writer,
                                    &json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "error": {
                                            "code": -32601,
                                            "message": format!("Method not supported by SayIt ACP client: {method}")
                                        }
                                    }),
                                )
                                .await;
                            });
                        }
                    }
                }

                let tail = stderr_buf
                    .lock()
                    .ok()
                    .map(|buf| buf.iter().cloned().collect::<Vec<_>>().join(" | "))
                    .unwrap_or_default();
                let reason = if tail.is_empty() {
                    "ACP Agent 进程已退出".to_string()
                } else {
                    format!("ACP Agent 进程已退出：{tail}")
                };
                mark_closed(&alive_flag, &pending_state, &turn_slot, &reason);
            }));
        }

        let mut conn = Self {
            stdin,
            child,
            child_pid,
            next_id: AtomicU64::new(1),
            pending,
            active_turn,
            stderr_lines,
            reader_handles: StdMutex::new(handles),
            alive,
            init: ParsedInit::default(),
        };

        let init_val = conn
            .request("initialize", build_initialize_params(), INIT_TIMEOUT)
            .await?;
        conn.init = parse_initialize_result(&init_val);
        Ok(conn)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn init_info(&self) -> &ParsedInit {
        &self.init
    }

    pub fn recent_stderr(&self) -> String {
        self.stderr_lines
            .lock()
            .ok()
            .map(|buf| buf.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self
                .pending
                .lock()
                .map_err(|_| "ACP 请求表锁失败".to_string())?;
            if guard.closed || !self.is_alive() {
                drop(guard);
                let tail = self.recent_stderr();
                return Err(if tail.is_empty() {
                    "ACP Agent 未运行".into()
                } else {
                    format!("ACP Agent 未运行：{tail}")
                });
            }
            guard.map.insert(id, tx);
        }
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(error) = write_json_line(&self.stdin, &payload).await {
            if let Ok(mut guard) = self.pending.lock() {
                guard.map.remove(&id);
            }
            return Err(error);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("ACP 连接在等待响应时断开".into()),
            Err(_) => {
                if let Ok(mut guard) = self.pending.lock() {
                    guard.map.remove(&id);
                }
                Err(format!("ACP 请求 {method} 超时（{} 秒）", timeout.as_secs()))
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        if !self.is_alive() {
            return Ok(());
        }
        write_json_line(
            &self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }),
        )
        .await
    }

    pub fn attach_turn_sink(
        &self,
        session_id: String,
    ) -> (mpsc::UnboundedReceiver<IncomingTurnEvent>, TurnSinkGuard) {
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut guard) = self.active_turn.lock() {
            *guard = Some(ActiveTurnSink { session_id, tx });
        }
        (
            rx,
            TurnSinkGuard {
                slot: self.active_turn.clone(),
            },
        )
    }

    fn abort_readers(&self) {
        if let Ok(mut handles) = self.reader_handles.lock() {
            for handle in handles.drain(..) {
                handle.abort();
            }
        }
    }

    pub async fn shutdown(&self) {
        mark_closed(
            &self.alive,
            &self.pending,
            &self.active_turn,
            "ACP Agent 连接已关闭",
        );
        {
            let mut stdin_guard = self.stdin.lock().await;
            *stdin_guard = None;
        }
        self.abort_readers();
        if let Some(pid) = self.child_pid {
            let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
        }
        let mut child = self.child.lock().await;
        let _ = child.kill().await;
        let _ = child.wait().await;
    }

    fn kill_inner(&self, wait_tree: bool) {
        let was_alive = self.alive.swap(false, Ordering::AcqRel);
        mark_closed(
            &self.alive,
            &self.pending,
            &self.active_turn,
            "ACP Agent 连接已终止",
        );
        if let Ok(mut stdin_guard) = self.stdin.try_lock() {
            *stdin_guard = None;
        }
        self.abort_readers();
        if let Ok(mut child) = self.child.try_lock() {
            let _ = child.start_kill();
        }
        if was_alive {
            if let Some(pid) = self.child_pid {
                if wait_tree {
                    kill_process_tree(pid);
                } else {
                    let _ = std::thread::Builder::new()
                        .name("acp-kill-tree".into())
                        .spawn(move || kill_process_tree(pid));
                }
            }
        }
    }

    /// 同步终止整棵子进程树，用于退出/重启/数据目录迁移前确保释放目录句柄。
    pub fn kill_immediately(&self) {
        self.kill_inner(true);
    }

    /// 非阻塞终止子进程树，用于配置更新或取消轮次时避免在 UI/Tokio 线程同步等待 `taskkill`。
    pub fn kill_nonblocking(&self) {
        self.kill_inner(false);
    }
}

impl Drop for AcpConnection {
    fn drop(&mut self) {
        self.kill_nonblocking();
    }
}

pub struct TurnSinkGuard {
    slot: Arc<StdMutex<Option<ActiveTurnSink>>>,
}

impl Drop for TurnSinkGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

fn mark_closed(
    alive: &AtomicBool,
    pending: &StdMutex<PendingState>,
    turn_slot: &StdMutex<Option<ActiveTurnSink>>,
    reason: &str,
) {
    alive.store(false, Ordering::Release);
    if let Ok(mut state) = pending.lock() {
        state.closed = true;
        for (_, tx) in state.map.drain() {
            let _ = tx.send(Err(reason.to_string()));
        }
    }
    if let Ok(mut guard) = turn_slot.lock() {
        *guard = None;
    }
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

async fn write_json_line(
    stdin: &Arc<AsyncMutex<Option<ChildStdin>>>,
    payload: &Value,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(payload).map_err(|e| format!("序列化 ACP 消息失败：{e}"))?;
    bytes.push(b'\n');
    let mut guard = stdin.lock().await;
    let writer = guard
        .as_mut()
        .ok_or_else(|| "ACP 标准输入管道已关闭".to_string())?;
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| format!("写入 ACP 管道失败：{e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("刷新 ACP 管道失败：{e}"))
}

fn format_rpc_error(err: &Value) -> String {
    let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("未知 ACP 错误");
    let detail = err
        .get("data")
        .and_then(|d| {
            d.as_str()
                .map(str::to_string)
                .or_else(|| d.get("details").and_then(Value::as_str).map(str::to_string))
                .or_else(|| d.get("message").and_then(Value::as_str).map(str::to_string))
        })
        .unwrap_or_default();
    if code == -32000 {
        return if detail.is_empty() {
            format!("Authentication required (-32000): {message}")
        } else {
            format!("Authentication required (-32000): {message} ({detail})")
        };
    }
    if detail.is_empty() {
        format!("ACP 错误 ({code}): {message}")
    } else {
        format!("ACP 错误 ({code}): {message} ({detail})")
    }
}
