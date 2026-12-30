// 内置输入法目前仅在 Windows 经 TSF/IPC 接线，非 Windows 保留跨平台模块与单测以防回归；
// 接入 macOS InputMethodKit 后移除此标记。
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

pub mod ai_completion;
pub mod ai_correction;
pub mod ai_rerank;
pub mod dictionary;
pub mod hotword_extractor;
pub mod msime;
#[cfg(windows)]
pub mod neural;
pub mod pinyin_table;
pub mod protocol;
pub mod screen_context;
pub mod session;

#[cfg(windows)]
pub mod installer_windows;
#[cfg(windows)]
pub mod ipc_windows;
#[cfg(not(windows))]
pub mod unsupported;

use serde::Serialize;

use crate::state::ImeSettings;

#[cfg(not(sayit_sdk_host))]
pub(crate) const IME_STATUS_CHANGED_EVENT: &str = "ime-status-changed";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeDownloadProgress {
    pub filename: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeStatusSnapshot {
    pub supported: bool,
    pub enabled: bool,
    pub registered: bool,
    pub ipc_running: bool,
    pub pipe_name: Option<String>,
    pub phase: String,
    pub active_sessions: usize,
    pub focused_app: Option<String>,
    pub ascii_mode: bool,
    pub protected_field: bool,
    pub download_progress: Option<ImeDownloadProgress>,
    pub last_error: Option<String>,
    pub dedicated_model: Option<String>,
    pub neural_model: Option<String>,
    pub neural_error: Option<String>,
    pub settings: ImeSettings,
}

#[cfg(not(sayit_sdk_host))]
mod desktop_runtime {
    use super::*;
    use std::sync::{Arc, Mutex};

    use tauri::{Emitter, Manager};

    use crate::ime::ai_completion::ImeAiCompleter;
    use crate::ime::ai_correction::ImeAiCorrector;
    use crate::ime::ai_rerank::ImeAiReranker;
    use crate::ime::msime::MsimeEngine;
    use crate::ime::screen_context::ImeScreenContextService;
    use crate::ime::session::{
        CandidateUiUpdate, ImeCommitBridge, LoopbackEngine, SessionEvent, SessionManager,
    };
    use crate::persistence::save_persisted_state;
    use crate::state::RuntimeState;

pub(crate) struct ImeRuntime {
    pub(crate) sessions: Arc<SessionManager>,
    pub(crate) screen_context: Arc<ImeScreenContextService>,
    pub(crate) ai_reranker: Arc<ImeAiReranker>,
    pub(crate) ai_completer: Arc<ImeAiCompleter>,
    pub(crate) ai_corrector: Arc<ImeAiCorrector>,
    msime_engine: Mutex<Option<Arc<MsimeEngine>>>,
    #[cfg(windows)]
    server: Mutex<Option<ipc_windows::IpcServerHandle>>,
    /// 串行化启停与提权注册/注销操作，防止并发写 `.part` 与重复弹出 UAC。
    lifecycle_op: tokio::sync::Mutex<()>,
    #[cfg(windows)]
    neural_io: tokio::sync::Mutex<()>,
    #[cfg(windows)]
    neural_cancel: Mutex<Option<tokio_util::sync::CancellationToken>>,
    phase: Mutex<String>,
    download_progress: Mutex<Option<ImeDownloadProgress>>,
    last_error: Mutex<Option<String>>,
}

impl Default for ImeRuntime {
    fn default() -> Self {
        Self {
            sessions: Arc::new(SessionManager::default()),
            screen_context: Arc::new(ImeScreenContextService::default()),
            ai_reranker: Arc::new(ImeAiReranker::default()),
            ai_completer: Arc::new(ImeAiCompleter::default()),
            ai_corrector: Arc::new(ImeAiCorrector::default()),
            msime_engine: Mutex::new(None),
            #[cfg(windows)]
            server: Mutex::new(None),
            lifecycle_op: tokio::sync::Mutex::new(()),
            #[cfg(windows)]
            neural_io: tokio::sync::Mutex::new(()),
            #[cfg(windows)]
            neural_cancel: Mutex::new(None),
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
    pub(crate) fn commit_bridge(&self) -> Arc<dyn ImeCommitBridge> {
        self.sessions.clone()
    }

    #[allow(dead_code)]
    pub(crate) fn active_msime_engine(&self) -> Option<Arc<MsimeEngine>> {
        self.msime_engine.lock().ok().and_then(|g| g.clone())
    }

    /// 数据目录迁移期间独占 IME 生命周期锁，防止并发启停/重载改写 `<data_root>/ime/`。
    pub(crate) async fn hold_for_data_root_migration(&self) -> tokio::sync::MutexGuard<'_, ()> {
        let guard = self.lifecycle_op.lock().await;
        #[cfg(windows)]
        {
            self.cancel_neural_load();
            // 持有生命周期锁时不能发起新下载，等当前文件操作和校准退出即可迁移。
            drop(self.neural_io.lock().await);
        }
        guard
    }

    #[cfg(windows)]
    fn cancel_neural_load(&self) {
        if let Some(cancel) = self
            .neural_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            cancel.cancel();
        }
    }
}

/// 将 `AppSettings.dictation_prefs` 中的快捷短语同步到内置输入法会话管理器，
/// 保存设置后立即生效无需重启。
pub(crate) fn sync_snippets(state: &RuntimeState) {
    let settings = state
        .app_settings
        .lock()
        .ok()
        .map(|s| {
            crate::application::snippets::parse_snippets_from_dictation_prefs(&s.dictation_prefs)
        })
        .unwrap_or_default();
    if !settings.snippets_enabled || settings.snippets.is_empty() {
        state.ime_runtime.sessions.set_snippets(Vec::new());
        return;
    }
    let pinyin = crate::application::snippets::shared_pinyin_table();
    let guard = pinyin.read().ok();
    let entries = settings
        .snippets
        .into_iter()
        .filter(|s| s.enabled && !s.content.is_empty())
        .map(|s| {
            let shortcut_code =
                crate::application::snippets::normalize_shortcut_code(&s.shortcut_code);
            let mut trigger_pinyins = Vec::new();
            let mut trigger_initials = Vec::new();
            if let Some(table) = guard.as_deref() {
                for raw in
                    std::iter::once(s.trigger.as_str()).chain(s.aliases.iter().map(String::as_str))
                {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(py) = table.encode_term(trimmed) {
                        if !trigger_pinyins.contains(&py) {
                            trigger_pinyins.push(py);
                        }
                    }
                    if let Some(init) = table.encode_initials(trimmed) {
                        if init.len() >= 2 && !trigger_initials.contains(&init) {
                            trigger_initials.push(init);
                        }
                    }
                }
            }
            crate::ime::session::ImeSnippetEntry {
                trigger: s.trigger.trim().to_string(),
                shortcut_code,
                trigger_pinyins,
                trigger_initials,
                content: s.content,
            }
        })
        .collect();
    state.ime_runtime.sessions.set_snippets(entries);
}

/// 释放旧会话和学习库租约后才可以准备新词库代次。
fn replace_engine_slot<E, R, O>(
    slot: &Mutex<Option<E>>,
    release_old: R,
    open_new: O,
) -> Result<(), String>
where
    R: FnOnce(E),
    O: FnOnce() -> Result<E, String>,
{
    let old = slot
        .lock()
        .map_err(|_| "水杉引擎槽锁不可用".to_string())?
        .take();
    if let Some(prev) = old {
        release_old(prev);
    }
    let next = open_new()?;
    let mut guard = slot.lock().map_err(|_| "水杉引擎槽锁不可用".to_string())?;
    *guard = Some(next);
    Ok(())
}

fn attach_candidate_bar(app: &tauri::AppHandle, runtime: &ImeRuntime) {
    let sessions = &runtime.sessions;
    // 仅在挂载时同步一次主题外观，避免按键热路径广播全悬浮窗 SetLook。
    crate::desktop::native_candidate::sync_initial_look(app);
    let sessions_for_action = sessions.clone();
    crate::desktop::native_candidate::set_action_handler(Some(Arc::new(move |action| {
        sessions_for_action.handle_candidate_bar_action(action);
    })));
    sessions.set_candidate_observer(Some(Arc::new(move |update| match update {
        CandidateUiUpdate::Sync {
            response,
            caret,
            ai_hint,
        } => {
            crate::desktop::native_candidate::sync_candidate_bar(&response, caret, ai_hint);
        }
        CandidateUiUpdate::MoveCaret(rect) => {
            crate::desktop::native_candidate::move_candidate_bar_caret(rect);
        }
        CandidateUiUpdate::Hide => {
            crate::desktop::native_candidate::hide_candidate_bar();
        }
    })));

    let app_handle = app.clone();
    let sessions_ref = Arc::clone(sessions);
    let screen_ctx = Arc::clone(&runtime.screen_context);
    let reranker = Arc::clone(&runtime.ai_reranker);
    let completer = Arc::clone(&runtime.ai_completer);
    let corrector = Arc::clone(&runtime.ai_corrector);
    sessions.set_event_observer(Some(Arc::new(move |event| match event {
        SessionEvent::FocusIn(sess) => {
            reranker.bump_generation(sess.session_id);
            completer.bump_generation(sess.session_id);
            corrector.bump_generation(sess.session_id);
            screen_ctx.on_session_focus_in(&app_handle, &sess);
        }
        SessionEvent::FocusOut(sid) => {
            reranker.bump_generation(sid);
            completer.bump_generation(sid);
            corrector.bump_generation(sid);
            screen_ctx.on_focus_lost();
        }
        SessionEvent::SessionRemoved(sid) => {
            reranker.clear_session(sid);
            completer.clear_session(sid);
            corrector.clear_session(sid);
        }
        SessionEvent::KeyActivity {
            session,
            key_revision,
            response,
            recent_committed,
            suppress_rerank,
        } => {
            reranker.bump_generation(session.session_id);
            completer.bump_generation(session.session_id);
            corrector.bump_generation(session.session_id);
            if suppress_rerank {
                return;
            }
            let state = app_handle.state::<RuntimeState>();
            if session.is_protected()
                || screen_context::is_session_blocked(&state, &session.app_name)
            {
                let msime = state.ime_runtime.active_msime_engine();
                screen_ctx.clear_all(msime.as_deref());
                return;
            }
            let settings = sessions_ref.current_settings();
            let cached_screen = screen_ctx.cached_context();
            let has_context = !recent_committed.trim().is_empty()
                || cached_screen
                    .as_ref()
                    .is_some_and(|c| !c.summary.trim().is_empty());
            if ai_rerank::should_trigger_rerank(&settings, &session, &response, has_context) {
                let sessions_cb = Arc::clone(&sessions_ref);
                reranker.schedule(
                    session.session_id,
                    key_revision,
                    response,
                    cached_screen,
                    recent_committed,
                    move |sid, rev, result| {
                        let _ = sessions_cb.apply_ai_rerank(sid, rev, result);
                    },
                );
            }
        }
        SessionEvent::CorrectionRequested {
            session,
            key_revision,
            input,
        } => {
            reranker.bump_generation(session.session_id);
            completer.bump_generation(session.session_id);
            let state = app_handle.state::<RuntimeState>();
            if session.is_protected()
                || screen_context::is_session_blocked(&state, &session.app_name)
            {
                let msime = state.ime_runtime.active_msime_engine();
                screen_ctx.clear_all(msime.as_deref());
                let _ = sessions_ref.apply_ai_correction(session.session_id, key_revision, None);
                return;
            }
            let cached_screen = screen_ctx.cached_context();
            let sessions_cb = Arc::clone(&sessions_ref);
            corrector.trigger(
                session.session_id,
                key_revision,
                input,
                cached_screen,
                move |sid, rev, suggestion| {
                    let _ = sessions_cb.apply_ai_correction(sid, rev, suggestion);
                },
            );
        }
    })));
}

fn detach_candidate_bar(runtime: &ImeRuntime) {
    runtime.sessions.set_event_observer(None);
    runtime.sessions.set_candidate_observer(None);
    runtime.screen_context.clear_all(None);
    crate::desktop::native_candidate::set_action_handler(None);
    crate::desktop::native_candidate::hide_candidate_bar();
}

/// 数据目录迁移或重置前暂停 IME 服务并彻底释放水杉学习库文件句柄，
/// 返回暂停前是否处于启用且已加载引擎的运行态，供迁移失败时回滚恢复。
pub(crate) fn suspend_for_migration(app: &tauri::AppHandle) -> bool {
    let state = app.state::<RuntimeState>();
    let was_active = state.ime.lock().map(|g| g.enabled).unwrap_or(false)
        && (state.ime_runtime.active_msime_engine().is_some()
            || state.ime_runtime.sessions.is_enabled());
    #[cfg(windows)]
    {
        stop_ipc_sync(&state.ime_runtime);
    }
    #[cfg(not(windows))]
    {
        state.ime_runtime.sessions.set_enabled(false);
    }
    release_engine_on_runtime(&state.ime_runtime);
    crate::providers::local_llm::release_ime_model();
    if was_active {
        state.ime_runtime.set_phase("disabled");
    }
    was_active
}

/// 数据目录迁移失败或原地热切后恢复 IME 引擎与 IPC；若恢复失败则显式停服并进入错误态，
/// 绝不悄然停留在 `LoopbackEngine` 回环调试态。
pub(crate) fn restore_after_failed_migration(app: &tauri::AppHandle, was_active: bool) {
    if was_active {
        restore_registered_ime(app);
    }
}

fn restore_registered_ime(app: &tauri::AppHandle) {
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
        if !installer_windows::is_tsf_registered() {
            state.ime_runtime.set_phase("unregistered");
            emit_status(app, &state);
            return;
        }
        match try_load_cached_msime_engine(app, &state.ime_runtime, &settings) {
            Ok(true) => {
                sync_snippets(&state);
                state.ime_runtime.sessions.set_settings(settings.clone());
                attach_candidate_bar(app, &state.ime_runtime);
                state.ime_runtime.sessions.set_enabled(true);
                if let Err(err) = ensure_ipc_started(&state.ime_runtime) {
                    release_engine_on_runtime(&state.ime_runtime);
                    state.ime_runtime.sessions.set_enabled(false);
                    state.ime_runtime.set_phase("error");
                    state.ime_runtime.set_error(Some(err));
                } else {
                    state.ime_runtime.set_phase("ready");
                    state.ime_runtime.set_error(None);
                    sync_dedicated_ime_model(app, &settings);
                    prepare_neural_model(app, &settings);
                }
            }
            Ok(false) => {
                release_engine_on_runtime(&state.ime_runtime);
                state.ime_runtime.sessions.set_enabled(false);
                state.ime_runtime.set_phase("error");
                state
                    .ime_runtime
                    .set_error(Some("未找到已缓存的水杉词库".to_string()));
            }
            Err(err) => {
                release_engine_on_runtime(&state.ime_runtime);
                state.ime_runtime.sessions.set_enabled(false);
                state.ime_runtime.set_phase("error");
                state
                    .ime_runtime
                    .set_error(Some(format!("加载水杉输入法失败：{err}")));
            }
        }
        emit_status(app, &state);
    }
}

fn release_engine_on_runtime(runtime: &ImeRuntime) {
    #[cfg(windows)]
    runtime.cancel_neural_load();
    detach_candidate_bar(runtime);
    runtime
        .sessions
        .set_engine(Arc::new(LoopbackEngine::default()));
    let existing = runtime
        .msime_engine
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(engine) = existing {
        engine.release();
    }
}

#[cfg(windows)]
fn sync_dedicated_ime_model(app: &tauri::AppHandle, settings: &ImeSettings) {
    let should_run =
        settings.enabled && (settings.ranking_mode.uses_sayit() || settings.ai_correction_enabled);
    if !should_run {
        tauri::async_runtime::spawn_blocking(crate::providers::local_llm::release_ime_model);
        return;
    }
    let model_path = crate::application::data_root::data_root(app)
        .ok()
        .and_then(|root| dictionary::default_ime_dirs(&root).ok())
        .and_then(|dirs| dictionary::find_dedicated_ime_model(&dirs.models_dir));
    let Some(model_path) = model_path else {
        return;
    };
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        match crate::providers::local_llm::ensure_ime_model_loaded(model_path).await {
            Ok((_, on_gpu)) => {
                let state = app_handle.state::<RuntimeState>();
                emit_status(&app_handle, &state);
                if on_gpu {
                    let (warm_key, warm_prefix) = state
                        .ime_runtime
                        .screen_context
                        .cached_context()
                        .filter(|ctx| !ctx.summary.is_empty())
                        .map(|ctx| {
                            (
                                ctx.context_key,
                                screen_context::format_llm_screen_prefix(&ctx.summary),
                            )
                        })
                        .unwrap_or_else(|| {
                            (
                                ai_rerank::DEFAULT_RERANK_PREFIX_KEY.to_string(),
                                ai_rerank::DEFAULT_RERANK_HEAD.to_string(),
                            )
                        });
                    let _ =
                        crate::providers::local_llm::warm_ime_prefix(warm_key, warm_prefix).await;
                }
            }
            Err(err) => {
                crate::application::diagnostics::event(
                    "warn",
                    "imeLlm.loadFailed",
                    serde_json::json!({ "error": err }),
                );
            }
        }
    });
}

// 模型准备只串行化同一目录下的文件操作，不占用启停和设置锁。
#[cfg(windows)]
fn prepare_neural_model(app: &tauri::AppHandle, settings: &ImeSettings) {
    let state = app.state::<RuntimeState>();
    let runtime = &state.ime_runtime;
    runtime.cancel_neural_load();
    if !settings.enabled || !settings.ranking_mode.uses_msime() {
        return;
    }
    let Some(engine) = runtime.active_msime_engine() else {
        return;
    };
    if matches!(engine.model_status(), Some(Ok(_))) {
        return;
    }
    let cancel = tokio_util::sync::CancellationToken::new();
    *runtime
        .neural_cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(cancel.clone());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<RuntimeState>();
        let _guard = state.ime_runtime.neural_io.lock().await;
        if cancel.is_cancelled() {
            return;
        }
        let result = neural::Model::prepare(&app, &cancel).await;
        if cancel.is_cancelled() {
            return;
        }
        if let Err(error) = &result {
            crate::application::diagnostics::event(
                "warn",
                "ime.msime.neuralFailed",
                serde_json::json!({"error":error}),
            );
        }
        engine.set_model(result);
        emit_status(&app, &state);
    });
}

#[cfg(windows)]
fn try_load_cached_msime_engine(
    app: &tauri::AppHandle,
    runtime: &ImeRuntime,
    settings: &ImeSettings,
) -> Result<bool, String> {
    let data_root = crate::application::data_root::data_root(app)?;
    let manifest = dictionary::load_ime_pack_manifest()?;
    let dirs = dictionary::default_ime_dirs(&data_root)?;
    if !dictionary::dictionary_ready(&dirs, &manifest.components.dictionary) {
        return Ok(false);
    }
    let resources = dirs.resources.clone();
    let readings = hotword_extractor::PinyinTable::load_from_resources(&resources)
        .map_err(|e| format!("读取水杉单字拼音失败：{e}"))?;
    runtime
        .sessions
        .set_engine(Arc::new(LoopbackEngine::default()));
    replace_engine_slot(
        &runtime.msime_engine,
        |old| old.release(),
        || {
            let handle = app.clone();
            MsimeEngine::open(dirs, settings.clone(), move |name| {
                screen_context::is_session_blocked(&handle.state::<RuntimeState>(), name)
            })
            .map(Arc::new)
        },
    )?;
    runtime.screen_context.reload_pinyin_table(readings);
    runtime.ai_reranker.reload_lexicon(&resources);
    if let Some(engine) = runtime.active_msime_engine() {
        runtime.sessions.set_engine(engine);
    }
    Ok(true)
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
        let registered = registered_override.unwrap_or_else(installer_windows::is_tsf_registered);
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
        let neural = state
            .ime_runtime
            .active_msime_engine()
            .and_then(|e| e.model_status());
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
            neural_model: neural
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|s| s.to_string()),
            neural_error: neural.and_then(Result::err),
            dedicated_model: crate::providers::local_llm::active_ime_model_name()
                .and_then(|(name, gpu)| gpu.then_some(name)),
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
        state.ime_runtime.sessions.set_settings(settings.clone());
        if !installer_windows::is_tsf_registered() {
            state.ime_runtime.set_phase("unregistered");
            state.ime_runtime.set_error(Some(
                "系统输入法尚未注册，请在设置中重新启用以完成注册".to_string(),
            ));
            return;
        }
        // 已注册的旧版安装只补词库，不触发系统重新注册。数据未就绪时不开放回环引擎。
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<RuntimeState>();
            let _guard = state.ime_runtime.lifecycle_op.lock().await;
            if !state.ime.lock().is_ok_and(|s| s.enabled)
                || state.ime_runtime.active_msime_engine().is_some()
            {
                return;
            }
            let result = async {
                let root = crate::application::data_root::data_root(&app)?;
                let dirs = dictionary::default_ime_dirs(&root)?;
                let manifest = dictionary::load_ime_pack_manifest()?;
                if !dictionary::dictionary_ready(&dirs, &manifest.components.dictionary) {
                    state.ime_runtime.set_phase("downloading");
                    dictionary::ensure_dictionary_ready(&app, |progress| {
                        state.ime_runtime.set_progress(Some(progress));
                        emit_status_with_registered(&app, &state, Some(true));
                    })
                    .await?;
                    state.ime_runtime.set_progress(None);
                }
                state.ime_runtime.set_phase("deploying");
                emit_status_with_registered(&app, &state, Some(true));
                let handle = app.clone();
                tokio::task::spawn_blocking(move || restore_registered_ime(&handle))
                    .await
                    .map_err(|err| format!("启动水杉输入法失败：{err}"))
            }
            .await;
            if let Err(err) = result {
                state.ime_runtime.set_progress(None);
                state.ime_runtime.set_error(Some(err));
                state.ime_runtime.set_phase("error");
                emit_status(&app, &state);
            }
        });
    }
}

#[cfg(windows)]
fn is_ipc_alive(runtime: &ImeRuntime) -> bool {
    runtime
        .server
        .lock()
        .map(|g| {
            g.as_ref()
                .is_some_and(ipc_windows::IpcServerHandle::is_alive)
        })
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
    release_engine_on_runtime(&state.ime_runtime);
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

        dictionary::ensure_dictionary_ready(app, |progress| {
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

        state.ime_runtime.set_phase("deploying");
        emit_status(app, &state);
        let settings_snapshot = state
            .ime
            .lock()
            .map(|g| g.clone().normalized())
            .unwrap_or_default();
        let handle = app.clone();
        let result = tokio::task::spawn_blocking(move || {
            let state = handle.state::<RuntimeState>();
            try_load_cached_msime_engine(&handle, &state.ime_runtime, &settings_snapshot)
        })
        .await
        .map_err(|e| format!("等待部署水杉引擎失败：{e}"))
        .and_then(|res| res)
        .and_then(|loaded| {
            loaded
                .then_some(())
                .ok_or_else(|| "水杉词库不完整".to_owned())
        });
        match result {
            Ok(()) => sync_snippets(&state),
            Err(err) => {
                stop_ipc_async(&state.ime_runtime).await;
                release_engine_on_runtime(&state.ime_runtime);
                state.ime_runtime.sessions.set_enabled(false);
                state.ime_runtime.set_phase("error");
                state.ime_runtime.set_error(Some(err.clone()));
                emit_status(app, &state);
                return Err(err);
            }
        }

        attach_candidate_bar(app, &state.ime_runtime);
        state.ime_runtime.sessions.set_enabled(true);
        if let Err(err) = ensure_ipc_started(&state.ime_runtime) {
            release_engine_on_runtime(&state.ime_runtime);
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
            state.ime_runtime.sessions.set_settings(guard.clone());
        }
        if let Err(err) = save_persisted_state(app, &state) {
            if let Ok(mut guard) = state.ime.lock() {
                guard.enabled = prev_enabled;
            }
            if !prev_enabled {
                stop_ipc_async(&state.ime_runtime).await;
                release_engine_on_runtime(&state.ime_runtime);
            }
            state.ime_runtime.set_phase("error");
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, &state);
            return Err(err);
        }

        state.ime_runtime.set_phase("ready");
        state.ime_runtime.set_error(None);
        if let Ok(guard) = state.ime.lock() {
            sync_dedicated_ime_model(app, &guard);
            prepare_neural_model(app, &guard);
        }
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
        release_engine_on_runtime(&state.ime_runtime);
        let _ = tokio::task::spawn_blocking(crate::providers::local_llm::release_ime_model).await;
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
    crate::application::data_root::ensure_writable(app)?;
    let _op_guard = state
        .ime_runtime
        .lifecycle_op
        .try_lock()
        .map_err(|_| "输入法正在启停或数据目录迁移中，请稍后再试".to_string())?;

    let normalized = next.normalized();
    let (keep_enabled, ranking_changed, merged_settings) = {
        let mut guard = state
            .ime
            .lock()
            .map_err(|_| "IME 设置锁不可用".to_string())?;
        // 启停系统注册与离线语法模型下载必须走专用异步命令，避免普通设置同步覆盖。
        let current_enabled = guard.enabled;
        let ranking_changed =
            guard.ranking_mode.uses_msime() != normalized.ranking_mode.uses_msime();
        let current_grammar = guard.grammar_model_enabled;
        let mut merged = normalized;
        merged.enabled = current_enabled;
        merged.grammar_model_enabled = current_grammar;
        state.ime_runtime.sessions.set_settings(merged.clone());
        *guard = merged.clone();
        (current_enabled, ranking_changed, merged)
    };
    save_persisted_state(app, state)?;

    #[cfg(windows)]
    if keep_enabled && installer_windows::is_tsf_registered() {
        let Some(engine) = state.ime_runtime.active_msime_engine() else {
            return Ok(build_status_snapshot(state));
        };
        if let Err(err) = engine.reconfigure(merged_settings.clone()) {
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, state);
            return Err(err);
        }
        if !merged_settings.screen_hotwords_enabled {
            state
                .ime_runtime
                .screen_context
                .clear_all(Some(engine.as_ref()));
            state
                .ime_runtime
                .screen_context
                .refresh_personal_hotwords_only(state, engine.as_ref());
        }
        attach_candidate_bar(app, &state.ime_runtime);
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
        sync_dedicated_ime_model(app, &merged_settings);
        if ranking_changed {
            prepare_neural_model(app, &merged_settings);
        }
    }
    #[cfg(not(windows))]
    let _ = (keep_enabled, ranking_changed, merged_settings);

    let snapshot = build_status_snapshot(state);
    emit_status(app, state);
    Ok(snapshot)
}

/// 异步启用或停用离线万象语法语言模型（开启时按需下载并 SHA256 校验，随后重载水杉会话）。
pub(crate) async fn set_grammar_model_enabled(
    app: &tauri::AppHandle,
    enabled: bool,
) -> Result<ImeStatusSnapshot, String> {
    #[cfg(not(windows))]
    {
        let _ = (app, enabled);
        return Err("当前平台暂不支持内置输入法离线语法语言模型".to_string());
    }

    #[cfg(windows)]
    {
        let state = app.state::<RuntimeState>();
        let _op_guard = state.ime_runtime.lifecycle_op.lock().await;
        crate::application::data_root::ensure_writable(app)?;

        let prev_phase = state.ime_runtime.phase();
        let prev_grammar = state
            .ime
            .lock()
            .map(|g| g.grammar_model_enabled)
            .unwrap_or(false);

        if enabled {
            state.ime_runtime.set_error(None);
            state.ime_runtime.set_phase("downloading");
            emit_status(app, &state);
            if let Err(err) = dictionary::ensure_grammar_model_ready(app, |progress| {
                state.ime_runtime.set_progress(Some(progress));
                emit_status(app, &state);
            })
            .await
            {
                state.ime_runtime.set_progress(None);
                state.ime_runtime.set_phase(&prev_phase);
                state.ime_runtime.set_error(Some(err.clone()));
                emit_status(app, &state);
                return Err(err);
            }
            state.ime_runtime.set_progress(None);
        }

        let next_settings = {
            let mut guard = state
                .ime
                .lock()
                .map_err(|_| "IME 设置锁不可用".to_string())?;
            guard.grammar_model_enabled = enabled;
            let cloned = guard.clone().normalized();
            state.ime_runtime.sessions.set_settings(cloned.clone());
            cloned
        };

        if let Some(engine) = state.ime_runtime.active_msime_engine() {
            state.ime_runtime.set_phase("deploying");
            emit_status(app, &state);
            let settings_for_reconfig = next_settings.clone();
            let reconfig_res =
                tokio::task::spawn_blocking(move || engine.reconfigure(settings_for_reconfig))
                    .await
                    .map_err(|e| format!("等待重载语法语言模型失败：{e}"))
                    .and_then(|inner| inner);
            if let Err(err) = reconfig_res {
                if let Ok(mut guard) = state.ime.lock() {
                    guard.grammar_model_enabled = prev_grammar;
                    state
                        .ime_runtime
                        .sessions
                        .set_settings(guard.clone().normalized());
                }
                state.ime_runtime.set_phase(&prev_phase);
                state.ime_runtime.set_error(Some(err.clone()));
                emit_status(app, &state);
                return Err(err);
            }
        }

        if let Err(err) = save_persisted_state(app, &state) {
            if let Ok(mut guard) = state.ime.lock() {
                guard.grammar_model_enabled = prev_grammar;
                state
                    .ime_runtime
                    .sessions
                    .set_settings(guard.clone().normalized());
            }
            state.ime_runtime.set_phase(&prev_phase);
            state.ime_runtime.set_error(Some(err.clone()));
            emit_status(app, &state);
            return Err(err);
        }

        let restored_phase = if next_settings.enabled && is_ipc_alive(&state.ime_runtime) {
            "ready".to_string()
        } else {
            prev_phase
        };
        state.ime_runtime.set_phase(&restored_phase);
        state.ime_runtime.set_error(None);
        let snapshot = build_status_snapshot(&state);
        emit_status(app, &state);
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_engine_releases_old_before_opening_new() {
        let slot: Mutex<Option<&'static str>> = Mutex::new(Some("old-engine"));
        let log: Mutex<Vec<String>> = Mutex::new(Vec::new());

        replace_engine_slot(
            &slot,
            |old| {
                log.lock().unwrap().push(format!("release:{old}"));
            },
            || {
                log.lock().unwrap().push("open:new-engine".to_string());
                Ok("new-engine")
            },
        )
        .unwrap();

        assert_eq!(
            *log.lock().unwrap(),
            vec!["release:old-engine", "open:new-engine"]
        );
        assert_eq!(*slot.lock().unwrap(), Some("new-engine"));
    }

    #[test]
    fn replace_engine_failure_leaves_slot_empty_after_releasing_old() {
        let slot: Mutex<Option<&'static str>> = Mutex::new(Some("old-engine"));
        let log: Mutex<Vec<String>> = Mutex::new(Vec::new());

        let err = replace_engine_slot(
            &slot,
            |old| {
                log.lock().unwrap().push(format!("release:{old}"));
            },
            || {
                log.lock().unwrap().push("open:fail".to_string());
                Err("boom".to_string())
            },
        )
        .unwrap_err();

        assert_eq!(err, "boom");
        assert_eq!(
            *log.lock().unwrap(),
            vec!["release:old-engine", "open:fail"]
        );
        assert_eq!(*slot.lock().unwrap(), None);
    }
}
}

#[cfg(not(sayit_sdk_host))]
pub(crate) use desktop_runtime::{
    build_status_snapshot, disable_ime, enable_ime, initialize_if_enabled,
    restore_after_failed_migration, set_grammar_model_enabled, shutdown, suspend_for_migration,
    sync_snippets, update_settings, ImeRuntime,
};
