use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, oneshot, watch};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcessToken,
};

use crate::ime::protocol::{
    read_frame, write_frame, ClientRequest, ServerPush, ServerResponse, ERR_INVALID_FRAME,
    MAX_FRAME_BYTES,
};
use crate::ime::session::SessionManager;

const PIPE_BUFFER_SIZE: u32 = MAX_FRAME_BYTES as u32;
/// 仅授予读写数据与属性（SYNCHRONIZE | READ_CONTROL | FILE_READ_DATA | FILE_WRITE_DATA |
/// FILE_READ_EA | FILE_WRITE_EA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES），
/// 显式排除 FILE_CREATE_PIPE_INSTANCE (0x0004)，防止沙盒/低权限进程抢占同名管道实例。
const PIPE_CLIENT_ACCESS_MASK: &str = "0x0012019B";

pub(crate) fn current_session_id() -> Result<u32, String> {
    let mut session_id: u32 = 0;
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) };
    if ok.is_err() {
        return Err("查询当前 Windows 会话 ID 失败".to_string());
    }
    Ok(session_id)
}

pub(crate) fn pipe_name_for_current_session() -> Result<String, String> {
    let session_id = current_session_id()?;
    Ok(format!(r"\\.\pipe\SayItImePipe_{session_id}"))
}

fn current_user_sid_string() -> Result<String, String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| format!("打开当前进程访问令牌失败：{e}"))?;

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return Err("查询当前用户 TokenUser 长度失败".to_string());
        }

        let mut buf = vec![0u8; needed as usize];
        let res = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        res.map_err(|e| format!("读取当前用户 TokenUser 失败：{e}"))?;

        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_pwstr = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_pwstr)
            .map_err(|e| format!("转换当前用户 SID 字符串失败：{e}"))?;
        let decoded = sid_pwstr
            .to_string()
            .map_err(|e| format!("解码 SID UTF-16 失败：{e}"));
        let _ = LocalFree(HLOCAL(sid_pwstr.0 as *mut c_void));
        decoded
    }
}

/// 构造允许当前用户（服务端自身创建后续监听实例需要 `GA`）、SYSTEM、管理员与
/// ALL APPLICATION PACKAGES (S-1-15-2-1) 连接并读写数据的管道安全描述符。
/// 仅对 AppContainer (`AC`) 排除 FILE_CREATE_PIPE_INSTANCE (0x0004) 防沙盒抢注；
/// 当前用户 SID 必须保留创建实例权限，否则非提权桌面进程在首个客户端接入后无法创建
/// 第二个管道实例而导致监听循环退出。
pub(crate) fn build_pipe_sddl() -> Result<String, String> {
    let user_sid = current_user_sid_string()?;
    Ok(format!(
        "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user_sid})(A;;{PIPE_CLIENT_ACCESS_MASK};;;AC)S:(ML;;NW;;;LW)"
    ))
}

fn create_secure_pipe_instance(
    pipe_name: &str,
    sddl: &str,
    first_instance: bool,
) -> Result<NamedPipeServer, String> {
    let wide_sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();

    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide_sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| format!("解析 Named Pipe SDDL 安全描述符失败：{e}"))?;
    }

    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };

    let created = unsafe {
        ServerOptions::new()
            .first_pipe_instance(first_instance)
            .access_inbound(true)
            .access_outbound(true)
            .reject_remote_clients(true)
            .in_buffer_size(PIPE_BUFFER_SIZE)
            .out_buffer_size(PIPE_BUFFER_SIZE)
            .create_with_security_attributes_raw(pipe_name, &mut sa as *mut _ as *mut c_void)
    };

    unsafe {
        if !sd.0.is_null() {
            let _ = LocalFree(HLOCAL(sd.0));
        }
    }

    created.map_err(|e| format!("创建 IME Named Pipe 实例 {pipe_name} 失败：{e}"))
}

fn verify_client_same_session(
    server: &NamedPipeServer,
    expected_session: u32,
) -> Result<u32, String> {
    let raw = server.as_raw_handle();
    let mut client_pid: u32 = 0;
    let mut client_session: u32 = 0;
    unsafe {
        GetNamedPipeClientProcessId(HANDLE(raw), &mut client_pid)
            .map_err(|e| format!("读取客户端 PID 失败：{e}"))?;
        ProcessIdToSessionId(client_pid, &mut client_session)
            .map_err(|e| format!("读取客户端会话 ID 失败：{e}"))?;
    }
    if client_session != expected_session {
        return Err(format!(
            "拒绝跨会话连接：客户端 PID={client_pid} 会话 {client_session} != 当前会话 {expected_session}"
        ));
    }
    Ok(client_pid)
}

struct LoopExitGuard {
    alive: Arc<AtomicBool>,
    stopped_tx: Option<oneshot::Sender<()>>,
}

impl Drop for LoopExitGuard {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Some(tx) = self.stopped_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub(crate) struct IpcServerHandle {
    pipe_name: String,
    alive: Arc<AtomicBool>,
    shutdown_tx: watch::Sender<bool>,
    stopped_rx: oneshot::Receiver<()>,
    task: tokio::task::JoinHandle<()>,
}

impl IpcServerHandle {
    pub(crate) fn start(sessions: Arc<SessionManager>) -> Result<Self, String> {
        let pipe_name = pipe_name_for_current_session()?;
        Self::start_on_pipe(pipe_name, sessions)
    }

    pub(crate) fn start_on_pipe(
        pipe_name: String,
        sessions: Arc<SessionManager>,
    ) -> Result<Self, String> {
        let handle = tokio::runtime::Handle::try_current()
            .unwrap_or_else(|_| tauri::async_runtime::handle().inner().clone());
        Self::start_on_pipe_with_handle(pipe_name, sessions, handle)
    }

    pub(crate) fn start_on_pipe_with_handle(
        pipe_name: String,
        sessions: Arc<SessionManager>,
        handle: tokio::runtime::Handle,
    ) -> Result<Self, String> {
        let expected_session = current_session_id()?;
        let sddl = build_pipe_sddl()?;

        // 同步线程（如 setup 或非 async 命令）调用时必须显式 enter Tokio 上下文，
        // 否则 NamedPipeServer 注册 IOCP 反应器会 panic。
        let first_server = {
            let _enter = handle.enter();
            create_secure_pipe_instance(&pipe_name, &sddl, true)?
        };

        let alive = Arc::new(AtomicBool::new(true));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (stopped_tx, stopped_rx) = oneshot::channel();
        let pipe_for_loop = pipe_name.clone();
        let alive_for_loop = alive.clone();

        let task = handle.spawn(async move {
            // 先声明退出守卫，确保其后声明的 `server` 监听句柄先于守卫释放，
            // 使 stop_async() 唤醒时操作系统侧首个管道实例已彻底释放。
            let _exit_guard = LoopExitGuard {
                alive: alive_for_loop,
                stopped_tx: Some(stopped_tx),
            };
            let mut server = first_server;
            let mut consecutive_errors: u32 = 0;

            loop {
                let connected = tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = server.connect() => res,
                };

                match connected {
                    Ok(()) => {
                        consecutive_errors = 0;
                        let client_pipe = server;
                        match create_secure_pipe_instance(&pipe_for_loop, &sddl, false) {
                            Ok(next) => {
                                server = next;
                                let mut conn_shutdown = shutdown_rx.clone();
                                let sessions_clone = sessions.clone();
                                tokio::spawn(async move {
                                    handle_client_connection(
                                        client_pipe,
                                        expected_session,
                                        sessions_clone,
                                        &mut conn_shutdown,
                                    )
                                    .await;
                                });
                            }
                            Err(err) => {
                                crate::application::diagnostics::event(
                                    "error",
                                    "ime.ipc.recreateFailed",
                                    serde_json::json!({ "error": err }),
                                );
                                let mut conn_shutdown = shutdown_rx.clone();
                                let sessions_clone = sessions.clone();
                                tokio::spawn(async move {
                                    handle_client_connection(
                                        client_pipe,
                                        expected_session,
                                        sessions_clone,
                                        &mut conn_shutdown,
                                    )
                                    .await;
                                });
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        consecutive_errors = consecutive_errors.saturating_add(1);
                        crate::application::diagnostics::event(
                            "warn",
                            "ime.ipc.acceptFailed",
                            serde_json::json!({
                                "error": err.to_string(),
                                "consecutive": consecutive_errors
                            }),
                        );
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        let backoff_ms = match consecutive_errors {
                            1 => 50,
                            2 => 100,
                            3 => 200,
                            _ => 500,
                        };
                        tokio::select! {
                            biased;
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    break;
                                }
                            }
                            _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                        }
                        match create_secure_pipe_instance(&pipe_for_loop, &sddl, false) {
                            Ok(next) => server = next,
                            Err(recreate_err) => {
                                crate::application::diagnostics::event(
                                    "error",
                                    "ime.ipc.recreateAfterErrorFailed",
                                    serde_json::json!({ "error": recreate_err }),
                                );
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            pipe_name,
            alive,
            shutdown_tx,
            stopped_rx,
            task,
        })
    }

    pub(crate) fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire) && !self.task.is_finished()
    }

    /// 异步关闭服务端并等待监听句柄彻底释放，避免紧随其后的重启撞 `first_pipe_instance` 冲突。
    pub(crate) async fn stop_async(self) {
        let _ = self.shutdown_tx.send(true);
        if tokio::time::timeout(Duration::from_millis(500), self.stopped_rx)
            .await
            .is_err()
        {
            self.task.abort();
            let _ = self.task.await;
        }
        self.alive.store(false, Ordering::Release);
    }

    /// 应用退出路径使用的非阻塞关闭入口。
    pub(crate) fn stop_sync(self) {
        let _ = self.shutdown_tx.send(true);
        self.task.abort();
        self.alive.store(false, Ordering::Release);
    }
}

enum OutboundFrame {
    Response(ServerResponse),
    Push(ServerPush),
}

async fn handle_client_connection(
    pipe: NamedPipeServer,
    expected_session: u32,
    sessions: Arc<SessionManager>,
    shutdown_rx: &mut watch::Receiver<bool>,
) {
    if let Err(reason) = verify_client_same_session(&pipe, expected_session) {
        crate::application::diagnostics::event(
            "warn",
            "ime.ipc.rejectedCrossSession",
            serde_json::json!({ "reason": reason }),
        );
        return;
    }

    let (mut reader, mut writer) = tokio::io::split(pipe);
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundFrame>(64);
    let (push_tx, mut push_rx) = mpsc::channel::<ServerPush>(32);

    let out_tx_for_push = out_tx.clone();
    let mut push_shutdown = shutdown_rx.clone();
    let push_forward = tokio::spawn(async move {
        loop {
            let next = tokio::select! {
                biased;
                _ = push_shutdown.changed() => {
                    if *push_shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                item = push_rx.recv() => item,
            };
            let Some(push) = next else {
                break;
            };
            if out_tx_for_push.send(OutboundFrame::Push(push)).await.is_err() {
                break;
            }
        }
    });

    let mut writer_shutdown = shutdown_rx.clone();
    let writer_task = tokio::spawn(async move {
        loop {
            let next = tokio::select! {
                biased;
                _ = writer_shutdown.changed() => {
                    if *writer_shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                item = out_rx.recv() => item,
            };
            let Some(frame) = next else {
                break;
            };
            let write_fut = async {
                match frame {
                    OutboundFrame::Response(resp) => write_frame(&mut writer, &resp).await,
                    OutboundFrame::Push(push) => write_frame(&mut writer, &push).await,
                }
            };
            let write_res = tokio::select! {
                biased;
                _ = writer_shutdown.changed() => {
                    if *writer_shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                res = write_fut => res,
            };
            if write_res.is_err() {
                break;
            }
        }
    });

    let mut conn_session_id: Option<u64> = None;
    loop {
        let next = tokio::select! {
            biased;
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            frame = read_frame(&mut reader) => frame,
        };

        let raw_payload = match next {
            Ok(Some(bytes)) => bytes,
            Ok(None) => break,
            Err(_) => break,
        };

        let response = match serde_json::from_slice::<ClientRequest>(&raw_payload) {
            Ok(req) => sessions.handle_request(req, &push_tx, &mut conn_session_id),
            Err(err) => ServerResponse::err(0, ERR_INVALID_FRAME, format!("JSON 解析失败：{err}")),
        };

        if out_tx.send(OutboundFrame::Response(response)).await.is_err() {
            break;
        }
    }

    if let Some(sid) = conn_session_id {
        sessions.remove_session(sid);
    }
    drop(push_tx);
    drop(out_tx);
    push_forward.abort();
    if tokio::time::timeout(Duration::from_millis(200), writer_task)
        .await
        .is_err()
    {
        // 写端被挂死客户端阻塞时直接放行退出，避免拖住连接关闭。
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ime::protocol::{ClientRequest, ServerPush, ServerResponse, PROTOCOL_VERSION};
    use crate::ime::session::ImeCommitBridge;
    use tokio::net::windows::named_pipe::ClientOptions;

    #[test]
    fn pipe_sddl_excludes_create_pipe_instance_bit() {
        let sddl = build_pipe_sddl().unwrap();
        let user_sid = current_user_sid_string().unwrap();
        assert!(sddl.contains(&format!("(A;;GA;;;{user_sid})")));
        assert!(sddl.contains(&format!("(A;;{PIPE_CLIENT_ACCESS_MASK};;;AC)")));
        assert!(!sddl.contains("GRGW"));
        assert!(sddl.contains("S:(ML;;NW;;;LW)"));
    }

    #[tokio::test]
    async fn named_pipe_roundtrip_key_and_voice_push() {
        let sessions = Arc::new(SessionManager::default());
        sessions.set_enabled(true);
        let pipe_name = format!(
            r"\\.\pipe\SayItImePipe_Test_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        let server = IpcServerHandle::start_on_pipe(pipe_name.clone(), sessions.clone())
            .expect("带 AppContainer/Low-IL ACL 的测试管道应能创建成功");
        assert!(server.is_alive());

        let client = ClientOptions::new()
            .read(true)
            .write(true)
            .open(&pipe_name)
            .expect("同会话客户端应能连接到测试管道");
        let (mut creader, mut cwriter) = tokio::io::split(client);

        let start_req = ClientRequest {
            v: PROTOCOL_VERSION,
            kind: "req".into(),
            id: 1,
            session_id: 0,
            op: "start_session".into(),
            payload: serde_json::json!({
                "app_name": "notepad.exe",
                "pid": std::process::id(),
                "tid": 1,
                "hwnd": 4096,
                "arch": "x64"
            }),
        };
        write_frame(&mut cwriter, &start_req).await.unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let start_resp: ServerResponse = serde_json::from_slice(&raw).unwrap();
        assert!(start_resp.ok);
        let sid = start_resp.data["session_id"].as_u64().unwrap();
        assert!(sid > 0);

        // 首个连接保持打开时，非提权服务端必须已成功创建第二个管道实例并持续存活。
        assert!(server.is_alive());
        let second_client = ClientOptions::new()
            .read(true)
            .write(true)
            .open(&pipe_name)
            .expect("服务端在首个连接接入后应能继续接受第二个并发客户端");
        drop(second_client);

        let focus_req = ClientRequest {
            v: PROTOCOL_VERSION,
            kind: "req".into(),
            id: 2,
            session_id: sid,
            op: "focus_in".into(),
            payload: serde_json::json!({
                "hwnd": 4096,
                "pid": std::process::id(),
                "tid": 1,
                "is_password": false,
                "is_readonly": false
            }),
        };
        write_frame(&mut cwriter, &focus_req).await.unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let focus_resp: ServerResponse = serde_json::from_slice(&raw).unwrap();
        assert!(focus_resp.ok);
        assert_eq!(sessions.active_ime_session_for_foreground(Some(4096)), Some(sid));

        let key_a = ClientRequest {
            v: PROTOCOL_VERSION,
            kind: "req".into(),
            id: 3,
            session_id: sid,
            op: "key_event".into(),
            payload: serde_json::json!({ "keycode": b'a' as u32, "mask": 0 }),
        };
        write_frame(&mut cwriter, &key_a).await.unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let resp_a: ServerResponse = serde_json::from_slice(&raw).unwrap();
        assert!(resp_a.ok);
        assert_eq!(resp_a.data["eaten"], true);
        assert_eq!(resp_a.data["preedit"], "a");

        sessions.push_voice_composition(sid, "你好世界", -1).unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let push: ServerPush = serde_json::from_slice(&raw).unwrap();
        assert_eq!(push.kind, "push");
        assert_eq!(push.op, "set_composition");
        assert_eq!(push.payload["text"], "你好世界");

        sessions.commit_voice_text(sid, "你好，说吧！").unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let push_commit: ServerPush = serde_json::from_slice(&raw).unwrap();
        assert_eq!(push_commit.op, "commit_text");
        assert_eq!(push_commit.payload["text"], "你好，说吧！");

        let end_req = ClientRequest {
            v: PROTOCOL_VERSION,
            kind: "req".into(),
            id: 4,
            session_id: sid,
            op: "end_session".into(),
            payload: serde_json::json!({}),
        };
        write_frame(&mut cwriter, &end_req).await.unwrap();
        let raw = read_frame(&mut creader).await.unwrap().unwrap();
        let end_resp: ServerResponse = serde_json::from_slice(&raw).unwrap();
        assert!(end_resp.ok);

        server.stop_async().await;
    }

    #[test]
    fn start_on_pipe_works_from_non_tokio_os_thread() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let handle = rt.handle().clone();
        let sessions = Arc::new(SessionManager::default());
        sessions.set_enabled(true);
        let pipe_name = format!(
            r"\\.\pipe\SayItImePipe_SyncThread_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );

        let pipe_for_thread = pipe_name.clone();
        let sessions_for_thread = sessions.clone();
        let server = std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            IpcServerHandle::start_on_pipe_with_handle(
                pipe_for_thread,
                sessions_for_thread,
                handle,
            )
        })
        .join()
        .unwrap()
        .expect("脱离 Tokio 线程启动 Named Pipe 不应 panic 或失败");

        assert!(server.is_alive());
        rt.block_on(async move {
            let client = ClientOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_name)
                .expect("应能连接至同步线程启动的管道");
            drop(client);
            server.stop_async().await;
        });
    }

    #[tokio::test]
    async fn stop_and_immediate_restart_succeeds_without_pipe_race() {
        let sessions = Arc::new(SessionManager::default());
        sessions.set_enabled(true);
        let pipe_name = format!(
            r"\\.\pipe\SayItImePipe_Restart_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );

        for round in 0..5 {
            let server = IpcServerHandle::start_on_pipe(pipe_name.clone(), sessions.clone())
                .unwrap_or_else(|e| panic!("第 {round} 轮重启创建首个管道实例失败：{e}"));
            let client = ClientOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_name)
                .expect("客户端应能连接");
            drop(client);
            server.stop_async().await;
        }
    }
}
