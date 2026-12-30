use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, PeekNamedPipe};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CONNECT_POLL: Duration = Duration::from_millis(10);
const CLIENT_LOCK_POLL: Duration = Duration::from_millis(5);
const MAX_RESPONSE_BYTES: usize = 128 * 1024;
const PROBE_TRIPLE: &str = "x86_64-pc-windows-msvc";

static PROBE_PATH: OnceLock<PathBuf> = OnceLock::new();
static CLIENT: OnceLock<Mutex<ProbeClient>> = OnceLock::new();
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProbeRequest {
    protocol_version: u32,
    request_id: u64,
    hwnd: i64,
    pid: u32,
    max_chars: usize,
    deep_clipboard: bool,
    selection_only: bool,
    reader_budget_ms: u32,
    cursor_x: Option<i32>,
    cursor_y: Option<i32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ProbeResponse {
    protocol_version: u32,
    request_id: u64,
    status: String,
    source: String,
    selected_text: String,
    focused_text: String,
    caret_context: String,
    visible_text: Vec<String>,
    document_text: Vec<String>,
    diagnostics: Vec<String>,
    selection_editable: Option<bool>,
    elapsed_ms: u64,
    truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProbeData {
    pub source: String,
    pub selected_text: String,
    pub focused_text: String,
    pub caret_context: String,
    pub visible_text: Vec<String>,
    pub document_text: Vec<String>,
    pub diagnostics: Vec<String>,
    pub elapsed_ms: u64,
    pub truncated: bool,
}

impl ProbeData {
    pub(crate) fn has_text_content(&self) -> bool {
        !self.selected_text.trim().is_empty()
            || !self.focused_text.trim().is_empty()
            || !self.caret_context.trim().is_empty()
            || self.visible_text.iter().any(|v| !v.trim().is_empty())
            || self.document_text.iter().any(|v| !v.trim().is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProbeOutcome {
    Captured(ProbeData),
    Sensitive,
    Empty(ProbeData),
    TimedOut,
    Unavailable(String),
}

#[derive(Default)]
struct ProbeClient {
    child: Option<Child>,
    pipe: Option<File>,
}

#[allow(dead_code)]
pub(crate) fn configure_path(path: PathBuf) {
    let _ = PROBE_PATH.set(path);
}

/// 定位 `context-probe.exe`：优先显式配置路径，其次主程序同目录，开发构建回退到 `../src-tauri/binaries/`。
pub(crate) fn resolve_probe_path() -> Option<PathBuf> {
    if let Some(configured) = PROBE_PATH.get().filter(|p| p.is_file()) {
        return Some(configured.clone());
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in [
            "context-probe.exe".to_owned(),
            format!("context-probe-{PROBE_TRIPLE}.exe"),
        ] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src-tauri/binaries")
            .join(format!("context-probe-{PROBE_TRIPLE}.exe"));
        if sidecar.is_file() {
            return Some(sidecar);
        }
    }
    None
}

pub(crate) fn source_label(source: &str) -> &'static str {
    match source {
        "ia2Text" => "IA2",
        "uiaTextPattern" => "UIA",
        "win32Message" => "Win32",
        "officeNative" => "Office",
        "msaa" => "MSAA",
        "clipboardDeep" | "clipboardSelection" => "Clipboard",
        _ => "Probe",
    }
}

fn pipe_available(file: &File) -> Result<u32, String> {
    let handle = HANDLE(file.as_raw_handle());
    let mut available = 0u32;
    unsafe {
        PeekNamedPipe(handle, None, 0, None, Some(&mut available), None)
            .map_err(|error| format!("读取文本探针管道状态失败：{error}"))?;
    }
    Ok(available)
}

fn wait_for_bytes(
    file: &File,
    count: usize,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("当前软件文本提取已取消".into());
        }
        if Instant::now() >= deadline {
            return Err("当前软件文本探针超时".into());
        }
        if pipe_available(file)? as usize >= count {
            return Ok(());
        }
        std::thread::sleep(CONNECT_POLL);
    }
}

impl ProbeClient {
    /// 关闭管道并异步优雅回收探针进程：避免在跨进程 UIA/COM/IA2 调用中途直接 TerminateProcess，
    /// 防止目标 Chromium/Electron/微信/飞书 UI 线程回复 RPC 时发生 AppHangB1。
    fn reset(&mut self) {
        self.pipe.take();
        if let Some(child) = self.child.take() {
            retire_child(child);
        }
    }

    /// 进程退出阶段同步终止探针，避免留下孤儿进程。
    fn terminate_now(&mut self) {
        self.pipe.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn ensure_connected(
        &mut self,
        executable: &Path,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<(), String> {
        if self.pipe.is_some()
            && self
                .child
                .as_mut()
                .and_then(|child| child.try_wait().ok())
                .flatten()
                .is_none()
        {
            return Ok(());
        }
        self.reset();
        let pipe_name = format!(
            r"\\.\pipe\say-it-context-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        let child = Command::new(executable)
            .arg("--pipe")
            .arg(&pipe_name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("启动当前软件文本探针失败：{error}"))?;
        let expected_pid = child.id();
        self.child = Some(child);

        loop {
            if cancelled.load(Ordering::Acquire) {
                self.reset();
                return Err("当前软件文本提取已取消".into());
            }
            if Instant::now() >= deadline {
                self.reset();
                return Err("启动当前软件文本探针超时".into());
            }
            match OpenOptions::new().read(true).write(true).open(&pipe_name) {
                Ok(file) => {
                    let mut server_pid = 0u32;
                    let verified = unsafe {
                        GetNamedPipeServerProcessId(HANDLE(file.as_raw_handle()), &mut server_pid)
                    }
                    .is_ok()
                        && server_pid == expected_pid;
                    if !verified {
                        drop(file);
                        self.reset();
                        return Err("当前软件文本探针命名管道服务端身份校验失败".into());
                    }
                    self.pipe = Some(file);
                    return Ok(());
                }
                Err(_) => {
                    if self
                        .child
                        .as_mut()
                        .and_then(|child| child.try_wait().ok())
                        .flatten()
                        .is_some()
                    {
                        self.reset();
                        return Err("当前软件文本探针启动后异常退出".into());
                    }
                    std::thread::sleep(CONNECT_POLL);
                }
            }
        }
    }

    fn request(
        &mut self,
        executable: &Path,
        request: &ProbeRequest,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<ProbeResponse, String> {
        if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("当前软件文本提取已取消或超时".into());
        }
        self.ensure_connected(executable, deadline, cancelled)?;
        if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("当前软件文本提取已取消或超时".into());
        }
        let body = serde_json::to_vec(request)
            .map_err(|error| format!("编码文本探针请求失败：{error}"))?;
        let length = u32::try_from(body.len()).map_err(|_| "文本探针请求过大")?;
        let pipe = self.pipe.as_mut().ok_or("文本探针管道未连接")?;
        if pipe.write_all(&length.to_le_bytes()).is_err()
            || pipe.write_all(&body).is_err()
            || pipe.flush().is_err()
        {
            self.reset();
            return Err("发送文本探针请求失败".into());
        }

        let pipe = self.pipe.as_ref().ok_or("文本探针管道未连接")?;
        if let Err(error) = wait_for_bytes(pipe, 4, deadline, cancelled) {
            self.reset();
            return Err(error);
        }
        let pipe = self.pipe.as_mut().ok_or("文本探针管道未连接")?;
        let mut length_bytes = [0u8; 4];
        if let Err(error) = pipe.read_exact(&mut length_bytes) {
            self.reset();
            return Err(format!("读取文本探针响应长度失败：{error}"));
        }
        let response_length = u32::from_le_bytes(length_bytes) as usize;
        if response_length == 0 || response_length > MAX_RESPONSE_BYTES {
            self.reset();
            return Err("文本探针返回了无效响应长度".into());
        }
        let pipe = self.pipe.as_ref().ok_or("文本探针管道未连接")?;
        if let Err(error) = wait_for_bytes(pipe, response_length, deadline, cancelled) {
            self.reset();
            return Err(error);
        }
        let pipe = self.pipe.as_mut().ok_or("文本探针管道未连接")?;
        let mut response = vec![0u8; response_length];
        if let Err(error) = pipe.read_exact(&mut response) {
            self.reset();
            return Err(format!("读取文本探针响应失败：{error}"));
        }
        serde_json::from_slice(&response).map_err(|error| format!("解析文本探针响应失败：{error}"))
    }
}

pub(crate) fn capture(
    hwnd: isize,
    pid: u32,
    cursor: Option<(i32, i32)>,
    max_chars: usize,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> ProbeOutcome {
    capture_with_executable(
        resolve_probe_path(),
        hwnd,
        pid,
        cursor,
        max_chars,
        deadline,
        cancelled,
    )
}

fn capture_with_executable(
    executable: Option<PathBuf>,
    hwnd: isize,
    pid: u32,
    cursor: Option<(i32, i32)>,
    max_chars: usize,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> ProbeOutcome {
    if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
        return ProbeOutcome::TimedOut;
    }
    let Some(executable) = executable.filter(|p| p.is_file()) else {
        return ProbeOutcome::Unavailable("当前软件文本探针不存在，已回退到 UIA".into());
    };
    let remaining_ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(u32::MAX as u128) as u32;
    let reader_budget_ms = remaining_ms.saturating_sub(120).clamp(150, 650);
    let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let request = ProbeRequest {
        protocol_version: 1,
        request_id,
        hwnd: hwnd as i64,
        pid,
        max_chars,
        deep_clipboard: false,
        selection_only: false,
        reader_budget_ms,
        cursor_x: cursor.map(|p| p.0),
        cursor_y: cursor.map(|p| p.1),
    };
    let client_lock = CLIENT.get_or_init(|| Mutex::new(ProbeClient::default()));
    // 前一条跨进程请求卡住时不能让新会话无限阻塞在 Mutex 上，超时即回退。
    let mut client = loop {
        match client_lock.try_lock() {
            Ok(client) => break client,
            Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return ProbeOutcome::TimedOut;
                }
                std::thread::sleep(CLIENT_LOCK_POLL);
            }
        }
    };
    if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
        return ProbeOutcome::TimedOut;
    }
    let response = match client.request(&executable, &request, deadline, cancelled) {
        Ok(res) => res,
        Err(err) => {
            return if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
                ProbeOutcome::TimedOut
            } else {
                ProbeOutcome::Unavailable(err)
            };
        }
    };
    if response.protocol_version != 1 || response.request_id != request_id {
        client.reset();
        return ProbeOutcome::Unavailable("文本探针响应与当前请求不匹配".into());
    }
    let data = ProbeData {
        source: response.source,
        selected_text: response.selected_text,
        focused_text: response.focused_text,
        caret_context: response.caret_context,
        visible_text: response.visible_text,
        document_text: response.document_text,
        diagnostics: response.diagnostics,
        elapsed_ms: response.elapsed_ms,
        truncated: response.truncated,
    };
    match response.status.as_str() {
        "sensitive" => ProbeOutcome::Sensitive,
        "captured" if data.has_text_content() => ProbeOutcome::Captured(data),
        "timedOut" => ProbeOutcome::TimedOut,
        "failed" => ProbeOutcome::Unavailable("文本探针读取失败".into()),
        _ => ProbeOutcome::Empty(data),
    }
}

fn retire_child(mut child: Child) {
    let _ = std::thread::Builder::new()
        .name("context-probe-reaper".into())
        .spawn(move || {
            let grace = Instant::now() + Duration::from_secs(3);
            while Instant::now() < grace {
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
}

#[allow(dead_code)]
pub(crate) fn shutdown() {
    if let Some(client) = CLIENT.get() {
        client
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .terminate_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_probe_binary_returns_unavailable_without_blocking() {
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_millis(500);
        let missing = std::env::temp_dir().join(format!(
            "sayit-missing-probe-{}.exe",
            uuid::Uuid::new_v4()
        ));
        let outcome = capture_with_executable(
            Some(missing),
            1234,
            5678,
            None,
            2000,
            deadline,
            &cancelled,
        );
        assert!(matches!(outcome, ProbeOutcome::Unavailable(_)));

        let none_outcome =
            capture_with_executable(None, 1234, 5678, None, 2000, deadline, &cancelled);
        assert!(matches!(none_outcome, ProbeOutcome::Unavailable(_)));
    }

    #[test]
    fn cancelled_probe_returns_timed_out_immediately() {
        let cancelled = AtomicBool::new(true);
        let deadline = Instant::now() + Duration::from_millis(500);
        let outcome = capture_with_executable(None, 1234, 5678, None, 2000, deadline, &cancelled);
        assert_eq!(outcome, ProbeOutcome::TimedOut);
    }

    #[test]
    fn probe_response_decodes_ia2_payload_and_source_labels() {
        let response: ProbeResponse = serde_json::from_str(
            r#"{
                "protocolVersion": 1,
                "requestId": 9,
                "status": "captured",
                "source": "ia2Text",
                "selectedText": "selected",
                "focusedText": "focused",
                "caretContext": "caret",
                "visibleText": ["line1", "line2"],
                "documentText": ["doc1"],
                "selectionEditable": true,
                "elapsedMs": 18,
                "truncated": false
            }"#,
        )
        .unwrap();
        assert_eq!(response.protocol_version, 1);
        assert_eq!(response.request_id, 9);
        assert_eq!(source_label(&response.source), "IA2");
        assert_eq!(response.visible_text, vec!["line1", "line2"]);
        assert_eq!(response.document_text, vec!["doc1"]);
        assert_eq!(response.selection_editable, Some(true));
    }
}
