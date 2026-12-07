pub(crate) mod protocol;
pub(crate) mod session;

#[cfg(windows)]
pub(crate) mod installer_windows;
#[cfg(windows)]
pub(crate) mod ipc_windows;
#[cfg(not(windows))]
pub(crate) mod unsupported;

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::ime::session::{ImeCommitBridge, SessionManager};
use crate::persistence::save_persisted_state;
use crate::state::{ImeSettings, RuntimeState};

pub(crate) const IME_STATUS_CHANGED_EVENT: &str = "ime-status-changed";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImeDownloadProgress {
    pub(crate) filename: String,
    pub(crate) downloaded_bytes: u64,
    pub(crate) total_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImeStatusSnapshot {
    pub(crate) supported: bool,
    pub(crate) enabled: bool,
    pub(crate) registered: bool,
    pub(crate) ipc_running: bool,
    pub(crate) pipe_name: Option<String>,
    pub(crate) phase: String,
    pub(crate) active_sessions: usize,
    pub(crate) focused_app: Option<String>,
    pub(crate) ascii_mode: bool,
    pub(crate) protected_field: bool,
    pub(crate) download_progress: Option<ImeDownloadProgress>,
    pub(crate) last_error: Option<String>,
    pub(crate) settings: ImeSettings,
}

pub(crate) struct ImeRuntime {
    pub(crate) sessions: Arc<SessionManager>,
    #[cfg(windows)]
    server: Mutex<Option<ipc_windows::IpcServerHandle>>,
    /// 串行化启停与提权注册/注销操作，防止并发写 `.part` 与重复弹出 UAC。
    lifecycle_op: tokio::sync::Mutex<()>,
    phase: Mutex<String>,
    download_progress: Mutex<Option<ImeDownloadProgress>>,
    last_error: Mutex<Option<String>>,
}

impl Default for ImeRuntime {
    fn default() -> Self {
        Self {
            sessions: Arc::new(SessionManager::default()),
            #[cfg(windows)]
            server: Mutex::new(None),
            lifecycle_op: tokio::sync::Mutex::new(()),
            phase: Mutex::new("disabled".to_string()),
            download_progress: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }
}

impl ImeRuntime {
    fn phase(&self) -> String {
        self.phase
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "disabled".to_string())
    }

    fn set_phase(&self, phase: &str) {
        if let Ok(mut guard) = self.phase.lock() {
            *guard = phase.to_string();
        }
    }

    fn set_progress(&self, progress: Option<ImeDownloadProgress>) {
        if let Ok(mut guard) = self.download_progress.lock() {
            *guard = progress;
        }
    }

    fn set_error(&self, error: Option<String>) {
        if let Ok(mut guard) = self.last_error.lock() {
            *guard = error;
        }
    }

    /// 供听写交付层查询焦点会话并推送语音原生流式预览与提交文本。
    #[allow(dead_code)]
    pub(crate) fn commit_bridge(&self) -> Arc<dyn ImeCommitBridge> {
        self.sessions.clone()
    }
}

fn emit_status_with_registered(
    app: &tauri::AppHandle,
    state: &RuntimeState,
    registered_override: Option<bool>,
) {
    let snapshot = build_status_snapshot_with_registered(state, registered_override);
    let _ = app.emit(IME_STATUS_CHANGED_EVENT, snapshot);
}

fn emit_status(app: &tauri::AppHandle, state: &RuntimeState) {
    emit_status_with_registered(app, state, None);
}

pub(crate) fn build_status_snapshot(state: &RuntimeState) -> ImeStatusSnapshot {
    build_status_snapshot_with_registered(state, None)
}

fn build_status_snapshot_with_registered(
    state: &RuntimeState,
    registered_override: Option<bool>,
) -> ImeStatusSnapshot {
    let settings = state
        .ime
        .lock()
        .map(|g| g.clone().normalized())
        .unwrap_or_default();

    #[cfg(not(windows))]
    {
        let _ = registered_override;
        return unsupported::unsupported_status(settings);
    }

    #[cfg(windows)]
    {
        let registered =
            registered_override.unwrap_or_else(installer_windows::is_tsf_registered);
        let (ipc_running, pipe_name) = state
            .ime_runtime
            .server
            .lock()
            .map(|g| match g.as_ref() {
                Some(handle) if handle.is_alive() => (true, Some(handle.pipe_name().to_string())),
                _ => (false, None),
            })
            .unwrap_or((false, None));
        let phase = state.ime_runtime.phase();
        let download_progress = state
            .ime_runtime
            .download_progress
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let last_error = state
            .ime_runtime
            .last_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let focused = state.ime_runtime.sessions.focused_session_snapshot();
        ImeStatusSnapshot {
            supported: true,
            enabled: settings.enabled,
            registered,
            ipc_running,
            pipe_name,
            phase,
            active_sessions: state.ime_runtime.sessions.active_session_count(),
            focused_app: focused.as_ref().map(|s| s.app_name.clone()),
            ascii_mode: focused.as_ref().is_some_and(|s| s.ascii_mode),
            protected_field: focused.as_ref().is_some_and(|s| s.is_protected()),
            download_progress,
            last_error,
            settings,
        }
    }
}

/// 应用启动时按配置初始化：默认 `enabled == false` 时不创建线程、不监听管道、不访问注册表。
pub(crate) fn initialize_if_enabled(app: &tauri::AppHandle) {
    let state = app.state::<RuntimeState>();
    let settings = state
        .ime
        .lock()
        .map(|g| g.clone().normalized())
        .unwrap_or_default();
    if !settings.enabled {
        return;
    }

    #[cfg(windows)]
    {
        state
            .ime_runtime
            .sessions
            .set_shift_toggle_en(settings.shift_toggle_en);
        if !installer_windows::is_tsf_registered() {
            state.ime_runtime.set_phase("unregistered");
            state.ime_runtime.set_error(Some(
                "系统输入法尚未注册，请在设置中重新启用以完成注册".to_string(),
            ));
            return;
        }
        state.ime_runtime.sessions.set_enabled(true);
        if let Err(err) = ensure_ipc_started(&state.ime_runtime) {
            state.ime_runtime.sessions.set_enabled(false);
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err));
        } else {
            state.ime_runtime.set_phase("ready");
            state.ime_runtime.set_error(None);
        }
    }
}

#[cfg(windows)]
fn is_ipc_alive(runtime: &ImeRuntime) -> bool {
    runtime
        .server
        .lock()
        .map(|g| g.as_ref().is_some_and(ipc_windows::IpcServerHandle::is_alive))
        .unwrap_or(false)
}

#[cfg(windows)]
fn ensure_ipc_started(runtime: &ImeRuntime) -> Result<(), String> {
    let mut guard = runtime
        .server
        .lock()
        .map_err(|_| "IME IPC 服务锁不可用".to_string())?;
    if let Some(existing) = guard.as_ref() {
        if existing.is_alive() {
            return Ok(());
        }
    }
    if let Some(dead) = guard.take() {
        dead.stop_sync();
    }
    let handle = ipc_windows::IpcServerHandle::start(runtime.sessions.clone())?;
    *guard = Some(handle);
    Ok(())
}

#[cfg(windows)]
async fn stop_ipc_async(runtime: &ImeRuntime) {
    runtime.sessions.set_enabled(false);
    let handle = runtime
        .server
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(handle) = handle {
        handle.stop_async().await;
    }
}

#[cfg(windows)]
fn stop_ipc_sync(runtime: &ImeRuntime) {
    runtime.sessions.set_enabled(false);
    if let Ok(mut guard) = runtime.server.lock() {
        if let Some(handle) = guard.take() {
            handle.stop_sync();
        }
    }
}

pub(crate) fn shutdown(app: &tauri::AppHandle) {
    let state = app.state::<RuntimeState>();
    #[cfg(windows)]
    {
        stop_ipc_sync(&state.ime_runtime);
    }
    #[cfg(not(windows))]
    {
        state.ime_runtime.sessions.set_enabled(false);
    }
}

pub(crate) async fn enable_ime(app: &tauri::AppHandle) -> Result<ImeStatusSnapshot, String> {
    #[cfg(not(windows))]
    {
        let _ = app;
        return Err("当前平台暂不支持启用系统级内置输入法".to_string());
    }

    #[cfg(windows)]
    {
        let state = app.state::<RuntimeState>();
        let _op_guard = state.ime_runtime.lifecycle_op.lock().await;

        let prev_enabled = state.ime.lock().map(|g| g.enabled).unwrap_or(false);
        let initial_registered = installer_windows::is_tsf_registered();

        state.ime_runtime.set_error(None);
        state.ime_runtime.set_phase("downloading");
        emit_status_with_registered(app, &state, Some(initial_registered));

        let cache_dir = installer_windows::ensure_tsf_dlls_cached(app, |progress| {
            state.ime_runtime.set_progress(Some(progress));
            emit_status_with_registered(app, &state, Some(initial_registered));
        })
        .await
        .map_err(|err| {
            state.ime_runtime.sessions.set_enabled(prev_enabled);
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_progress(None);
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status_with_registered(app, &state, Some(initial_registered));
            err
        })?;

        state.ime_runtime.set_progress(None);
        state.ime_runtime.set_phase("registering");
        emit_status_with_registered(app, &state, Some(initial_registered));

        let dir_for_task = cache_dir.clone();
        let reg_result = tokio::task::spawn_blocking(move || {
            installer_windows::invoke_elevated_register(&dir_for_task)
        })
        .await
        .map_err(|e| format!("等待提权注册线程失败：{e}"));

        if let Err(err) = reg_result.and_then(|inner| inner) {
            state.ime_runtime.sessions.set_enabled(prev_enabled);
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, &state);
            return Err(err);
        }

        state.ime_runtime.sessions.set_enabled(true);
        if let Err(err) = ensure_ipc_started(&state.ime_runtime) {
            state.ime_runtime.sessions.set_enabled(prev_enabled);
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, &state);
            return Err(err);
        }

        {
            let mut guard = state
                .ime
                .lock()
                .map_err(|_| "IME 设置锁不可用".to_string())?;
            guard.enabled = true;
            state
                .ime_runtime
                .sessions
                .set_shift_toggle_en(guard.shift_toggle_en);
        }
        if let Err(err) = save_persisted_state(app, &state) {
            if let Ok(mut guard) = state.ime.lock() {
                guard.enabled = prev_enabled;
            }
            if !prev_enabled {
                stop_ipc_async(&state.ime_runtime).await;
            }
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, &state);
            return Err(err);
        }

        state.ime_runtime.set_phase("ready");
        state.ime_runtime.set_error(None);
        let snapshot = build_status_snapshot(&state);
        emit_status(app, &state);
        Ok(snapshot)
    }
}

pub(crate) async fn disable_ime(
    app: &tauri::AppHandle,
    unregister: bool,
) -> Result<ImeStatusSnapshot, String> {
    let state = app.state::<RuntimeState>();
    let _op_guard = state.ime_runtime.lifecycle_op.lock().await;

    let prev_enabled = state.ime.lock().map(|g| g.enabled).unwrap_or(false);
    let prev_phase = state.ime_runtime.phase();

    #[cfg(windows)]
    {
        let was_ipc_running = is_ipc_alive(&state.ime_runtime);
        if unregister && installer_windows::is_tsf_registered() {
            state.ime_runtime.set_phase("unregistering");
            state.ime_runtime.set_error(None);
            emit_status(app, &state);
            let res = tokio::task::spawn_blocking(installer_windows::invoke_elevated_unregister)
                .await
                .map_err(|e| format!("等待提权注销线程失败：{e}"))
                .and_then(|inner| inner);
            if let Err(err) = res {
                // 用户取消 UAC 或注销失败：恢复既有运行态，避免把仍在使用的输入法置为半关闭态。
                let restored_phase = if prev_enabled && was_ipc_running {
                    "ready".to_string()
                } else {
                    prev_phase
                };
                state.ime_runtime.sessions.set_enabled(prev_enabled);
                state.ime_runtime.set_phase(&restored_phase);
                state.ime_runtime.set_error(Some(err.clone()));
                emit_status(app, &state);
                return Err(err);
            }
        }
        stop_ipc_async(&state.ime_runtime).await;
    }

    #[cfg(not(windows))]
    {
        let _ = (unregister, prev_phase);
        state.ime_runtime.sessions.set_enabled(false);
    }

    {
        let mut guard = state
            .ime
            .lock()
            .map_err(|_| "IME 设置锁不可用".to_string())?;
        guard.enabled = false;
    }
    if let Err(err) = save_persisted_state(app, &state) {
        if let Ok(mut guard) = state.ime.lock() {
            guard.enabled = prev_enabled;
        }
        state.ime_runtime.set_phase("error");
        state.ime_runtime.set_error(Some(err.clone()));
        emit_status(app, &state);
        return Err(err);
    }

    state.ime_runtime.set_phase("disabled");
    state.ime_runtime.set_progress(None);
    state.ime_runtime.set_error(None);
    let snapshot = build_status_snapshot(&state);
    emit_status(app, &state);
    Ok(snapshot)
}

pub(crate) fn update_settings(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    next: ImeSettings,
) -> Result<ImeStatusSnapshot, String> {
    let normalized = next.normalized();
    let keep_enabled = {
        let mut guard = state
            .ime
            .lock()
            .map_err(|_| "IME 设置锁不可用".to_string())?;
        // 启停系统注册必须显式走 enable_ime / disable_ime，避免普通设置更新静默修改开关态。
        let current_enabled = guard.enabled;
        let mut merged = normalized;
        merged.enabled = current_enabled;
        state
            .ime_runtime
            .sessions
            .set_shift_toggle_en(merged.shift_toggle_en);
        *guard = merged;
        current_enabled
    };
    save_persisted_state(app, state)?;

    #[cfg(windows)]
    if keep_enabled && installer_windows::is_tsf_registered() {
        state.ime_runtime.sessions.set_enabled(true);
        if let Err(err) = ensure_ipc_started(&state.ime_runtime) {
            state.ime_runtime.sessions.set_enabled(false);
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, state);
            return Err(err);
        }
        state.ime_runtime.set_phase("ready");
        state.ime_runtime.set_error(None);
    }
    #[cfg(not(windows))]
    let _ = keep_enabled;

    let snapshot = build_status_snapshot(state);
    emit_status(app, state);
    Ok(snapshot)
}
