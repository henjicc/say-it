//! ACP 常驻子进程池、助手多轮会话复用、空沙箱目录隔离与空闲回收。

use crate::providers::ProviderProfile;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::client::{AcpConnection, IncomingTurnEvent};
use super::presets::{acp_preset_from_kind, resolve_launch_for_profile, AcpPresetId, ResolvedLaunch};
use super::protocol::{
    build_new_session_params, build_permission_response, build_prompt_blocks, match_mode_option,
    match_reasoning_option, parse_config_options, parse_load_session_result,
    parse_new_session_result, AcpAgentSnapshot, AcpImageInput, AcpModelReasoningMeta,
    AcpPermissionMode, AcpProbeResult, AcpPromptResult, AcpStreamEvent, ParsedPermissionRequest,
    ParsedSession,
};

const SESSION_NEW_TIMEOUT: Duration = Duration::from_secs(25);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(15);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(180);
/// 发送 `session/cancel` 后给 Agent 收尾的宽限时间，超时则强杀以免锁死后续请求。
const CANCEL_GRACE: Duration = Duration::from_secs(3);
/// 关闭常驻保活时，空闲超过 3 分钟自动退出子进程释放内存。
const IDLE_LINGER: Duration = Duration::from_secs(3 * 60);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WorkerKey {
    provider_id: String,
    launch_signature: String,
}

impl WorkerKey {
    fn new(provider_id: &str, launch: &ResolvedLaunch) -> Self {
        Self {
            provider_id: provider_id.to_string(),
            launch_signature: format!(
                "{}|{}",
                launch.program.display(),
                launch.args.join("\u{1f}"),
            ),
        }
    }
}

struct PooledWorker {
    conn: Arc<AcpConnection>,
    /// 同一个子进程一次执行一个 prompt 轮次，保证 `session/update` 与权限回调不串台。
    turn_lock: Arc<AsyncMutex<()>>,
    keep_loaded: AtomicBool,
    in_flight: AtomicUsize,
    last_used: StdMutex<Instant>,
}

impl PooledWorker {
    fn touch(&self) {
        if let Ok(mut guard) = self.last_used.lock() {
            *guard = Instant::now();
        }
    }

    fn idle_for(&self) -> Duration {
        self.last_used
            .lock()
            .map(|t| t.elapsed())
            .unwrap_or_default()
    }

    fn begin_in_flight(self: &Arc<Self>) -> InFlightGuard {
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        self.touch();
        InFlightGuard {
            worker: self.clone(),
        }
    }
}

struct InFlightGuard {
    worker: Arc<PooledWorker>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.worker.touch();
        self.worker.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 当调用方直接 drop `run_prompt` Future 或取消宽限超时时，中止后台任务并销毁连接防止孤儿轮次串台。
struct PromptTurnDropGuard {
    abort_handle: AbortHandle,
    conn: Arc<AcpConnection>,
    disarmed: bool,
}

impl PromptTurnDropGuard {
    fn disarm(&mut self) {
        self.disarmed = true;
    }

    fn abort_and_kill(&mut self) {
        if !self.disarmed {
            self.disarmed = true;
            self.abort_handle.abort();
            self.conn.kill_nonblocking();
        }
    }
}

impl Drop for PromptTurnDropGuard {
    fn drop(&mut self) {
        self.abort_and_kill();
    }
}

#[derive(Clone, Debug)]
struct ReusableSession {
    worker_key: WorkerKey,
    session_id: String,
    permission_mode: AcpPermissionMode,
    allow_web: bool,
    cwd: String,
    meta: ParsedSession,
}

pub struct AcpPermissionPrompt {
    pub request_id: String,
    pub title: String,
    pub detail: String,
    pub decision: oneshot::Sender<bool>,
}

#[derive(Clone, Debug)]
pub struct AcpResumeSession {
    pub session_id: String,
    pub cwd: String,
    pub permission_mode: AcpPermissionMode,
    pub allow_web: bool,
}

pub struct AcpPromptInput {
    pub system_prompt: String,
    pub user_prompt: String,
    pub images: Vec<AcpImageInput>,
    /// 首次新建会话且存在历史轮次时附带的前置上下文摘要。
    pub history_prefix: String,
    pub model: String,
    pub reasoning_effort: String,
    pub permission_mode: AcpPermissionMode,
    /// 是否允许 Agent 联网检索/抓取网页；关闭时在提示词与 `fetch` 权限拦截层双重约束。
    pub allow_web: bool,
    /// 智能助手问答时可指定工作目录；润色/改写/纯对话固定为 `None`（使用空沙箱）。
    pub workspace_dir: Option<PathBuf>,
    /// 传入时复用同一个 ACP Session（用于智能助手多轮对话）。
    pub reuse_session_key: Option<String>,
    /// 从历史记录恢复时传入落盘的 ACP 会话凭据；仅在 `cwd`、`permission_mode` 与 `allow_web` 全部一致且
    /// Agent 声明支持 `loadSession` 时通过 `session/load` 原生续聊，否则回退 `session/new` + 历史上下文。
    pub resume_session: Option<AcpResumeSession>,
}

#[derive(Default)]
pub struct AcpRuntime {
    workers: StdMutex<HashMap<WorkerKey, Arc<PooledWorker>>>,
    sessions: StdMutex<HashMap<String, ReusableSession>>,
}

impl AcpRuntime {
    fn sandbox_dir() -> Result<PathBuf, String> {
        let base = crate::application::data_root::current_data_root()
            .unwrap_or_else(|| std::env::temp_dir().join("sayit-acp"));
        let dir = base.join("acp-sandbox");
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("创建 ACP 沙箱目录失败：{error}"))?;
        Ok(dir)
    }

    fn effective_cwd(
        permission_mode: AcpPermissionMode,
        workspace_dir: Option<&PathBuf>,
    ) -> Result<PathBuf, String> {
        if permission_mode != AcpPermissionMode::NoTools {
            if let Some(dir) = workspace_dir.filter(|p| p.is_dir()) {
                return Ok(dir.clone());
            }
        }
        Self::sandbox_dir()
    }

    async fn get_or_spawn_worker(
        &self,
        profile: &ProviderProfile,
        launch: &ResolvedLaunch,
        cwd: &PathBuf,
    ) -> Result<(WorkerKey, Arc<PooledWorker>), String> {
        let key = WorkerKey::new(&profile.id, launch);
        if let Some(existing) = self
            .workers
            .lock()
            .ok()
            .and_then(|map| map.get(&key).cloned())
        {
            if existing.conn.is_alive() {
                existing.keep_loaded.store(profile.keep_loaded, Ordering::Relaxed);
                existing.touch();
                return Ok((key, existing));
            }
            if let Ok(mut map) = self.workers.lock() {
                map.remove(&key);
            }
        }

        let conn = AcpConnection::spawn(launch, cwd).await?;
        let worker = Arc::new(PooledWorker {
            conn: Arc::new(conn),
            turn_lock: Arc::new(AsyncMutex::new(())),
            keep_loaded: AtomicBool::new(profile.keep_loaded),
            in_flight: AtomicUsize::new(0),
            last_used: StdMutex::new(Instant::now()),
        });
        if let Ok(mut map) = self.workers.lock() {
            // 同一 provider 切换了启动参数（如切到 bypass）时允许并存，不打断其它场景；
            // 但移除已死亡的旧 worker。
            map.retain(|_, w| w.conn.is_alive());
            map.insert(key.clone(), worker.clone());
        }
        Ok((key, worker))
    }

    /// 探测 ACP Agent 连通性、登录态、能力标志与可用模型列表。
    pub async fn probe_profile(&self, profile: &ProviderProfile) -> Result<AcpProbeResult, String> {
        let preset = acp_preset_from_kind(&profile.kind)
            .ok_or_else(|| format!("{} 不是 ACP Agent 供应商", profile.display_name))?;
        let launch = resolve_launch_for_profile(profile, AcpPermissionMode::NoTools)?;
        let sandbox = Self::sandbox_dir()?;
        let (_, worker) = self.get_or_spawn_worker(profile, &launch, &sandbox).await?;
        let _in_flight = worker.begin_in_flight();
        let _guard = worker.turn_lock.lock().await;
        worker.touch();

        let init = worker.conn.init_info().clone();
        let cwd_str = sandbox.to_string_lossy().to_string();
        let new_params =
            build_new_session_params(&cwd_str, None, &init, preset, AcpPermissionMode::NoTools);

        let mut snapshot = AcpAgentSnapshot {
            agent_name: init.agent_name.clone(),
            agent_title: init.agent_title.clone(),
            agent_version: init.agent_version.clone(),
            supports_image: init.supports_image,
            supports_system_prompt_append: init.supports_system_prompt_append,
            supports_system_prompt_override: init.supports_system_prompt_override,
            supports_close: init.supports_close,
            auth_methods: init.auth_methods.clone(),
            detected_runtime: launch.runtime_label.clone(),
            ..Default::default()
        };

        match worker
            .conn
            .request("session/new", new_params, SESSION_NEW_TIMEOUT)
            .await
        {
            Ok(session_val) => {
                let parsed = parse_new_session_result(&session_val)?;
                let mut model_reasoning = parsed.model_reasoning.clone();
                if let Some(model_cfg_id) = parsed.model_config_id.as_deref() {
                    let initial_model = parsed.current_model.as_deref().unwrap_or_default();
                    let fallback_meta = AcpModelReasoningMeta {
                        config_id: parsed.reasoning_config_id.clone(),
                        default_value: parsed.current_reasoning.clone(),
                        options: parsed.reasoning_options.clone(),
                        legacy_variant_models: HashMap::new(),
                    };
                    if !initial_model.is_empty() {
                        model_reasoning.insert(initial_model.to_string(), fallback_meta.clone());
                    }
                    // 依据 ACP v1 标准：切换 `model` 配置项会同步返回该模型实际支持的 `thought_level` 档位
                    //（不支持思考调节的模型会省略 `thought_level`）。
                    for model in parsed.models.iter().take(20) {
                        if model.id == initial_model {
                            continue;
                        }
                        let resp = worker
                            .conn
                            .request(
                                "session/set_config_option",
                                json!({
                                    "sessionId": parsed.session_id,
                                    "configId": model_cfg_id,
                                    "value": model.id,
                                }),
                                Duration::from_secs(5),
                            )
                            .await;
                        if let Ok(val) = resp {
                            if let Some(opts) = val.get("configOptions").and_then(|v| v.as_array()) {
                                let cfg = parse_config_options(opts);
                                model_reasoning.insert(
                                    model.id.clone(),
                                    AcpModelReasoningMeta {
                                        config_id: cfg.reasoning_config_id,
                                        default_value: cfg.current_reasoning,
                                        options: cfg.reasoning_options,
                                        legacy_variant_models: HashMap::new(),
                                    },
                                );
                                continue;
                            }
                        }
                        model_reasoning.insert(model.id.clone(), fallback_meta.clone());
                    }
                }
                if init.supports_close {
                    let _ = worker
                        .conn
                        .request(
                            "session/close",
                            json!({ "sessionId": parsed.session_id }),
                            CONFIG_TIMEOUT,
                        )
                        .await;
                }
                let mut union_reasoning = parsed.available_reasoning_values.clone();
                for meta in model_reasoning.values() {
                    for opt in &meta.options {
                        if !union_reasoning.iter().any(|v| v == &opt.value) {
                            union_reasoning.push(opt.value.clone());
                        }
                    }
                }
                snapshot.ready = true;
                snapshot.auth_required = false;
                snapshot.model_config_id = parsed.model_config_id.clone();
                snapshot.reasoning_config_id = parsed.reasoning_config_id.clone();
                snapshot.mode_config_id = parsed.mode_config_id.clone();
                snapshot.available_reasoning_values = union_reasoning;
                snapshot.available_modes = parsed.available_modes.clone();
                snapshot.model_reasoning = model_reasoning;
                snapshot.auth_hint = describe_auth_methods(preset, &init.auth_methods);
                Ok(AcpProbeResult {
                    snapshot,
                    models: parsed.models,
                    current_model: parsed.current_model,
                })
            }
            Err(error) => {
                let auth_required = error.contains("-32000")
                    || error.to_ascii_lowercase().contains("authentication required");
                snapshot.ready = false;
                snapshot.auth_required = auth_required;
                snapshot.last_error = error;
                snapshot.auth_hint = if auth_required {
                    crate::i18n::tr3(
                        "尚未登录该 Agent，请点击「登录」完成后再重新检测",
                        "尚未登入該 Agent，請點擊「登入」完成後再重新偵測",
                        "Not signed in yet. Click Sign In, finish login, then click Check Connection.",
                    )
                    .into()
                } else {
                    describe_auth_methods(preset, &init.auth_methods)
                };
                Ok(AcpProbeResult {
                    snapshot,
                    models: Vec::new(),
                    current_model: None,
                })
            }
        }
    }

    /// 执行一次 ACP 对话轮次（支持流式文本/思考/工具步骤与回答窗行内权限审批）。
    pub async fn run_prompt<F, P>(
        &self,
        profile: &ProviderProfile,
        input: AcpPromptInput,
        cancellation: CancellationToken,
        mut on_event: F,
        mut on_permission: P,
    ) -> Result<AcpPromptResult, String>
    where
        F: FnMut(AcpStreamEvent),
        P: FnMut(AcpPermissionPrompt),
    {
        let preset = acp_preset_from_kind(&profile.kind)
            .ok_or_else(|| format!("{} 不是 ACP Agent 供应商", profile.display_name))?;
        let launch = resolve_launch_for_profile(profile, input.permission_mode)?;
        let cwd = Self::effective_cwd(input.permission_mode, input.workspace_dir.as_ref())?;
        let cwd_str = cwd.to_string_lossy().to_string();

        let (worker_key, worker) = self.get_or_spawn_worker(profile, &launch, &cwd).await?;
        let _in_flight = worker.begin_in_flight();
        let _turn_guard = worker.turn_lock.lock().await;
        worker.touch();

        let init = worker.conn.init_info().clone();

        // 判断是否可复用已绑定的多轮会话；若活跃会话存在但参数变更，必须重建而不得复活旧会话。
        let (reused, had_mismatched_active) = match input.reuse_session_key.as_ref() {
            Some(key) => self
                .sessions
                .lock()
                .ok()
                .and_then(|map| map.get(key).cloned())
                .map(|s| {
                    let matches = s.worker_key == worker_key
                        && s.cwd == cwd_str
                        && s.permission_mode == input.permission_mode
                        && s.allow_web == input.allow_web;
                    if matches {
                        (Some(s), false)
                    } else {
                        (None, true)
                    }
                })
                .unwrap_or((None, false)),
            None => (None, false),
        };

        let (session_id, session_meta, is_fresh_session) = if let Some(existing) = reused {
            (existing.session_id, existing.meta, false)
        } else {
            if had_mismatched_active {
                if let Some(key) = input.reuse_session_key.as_deref() {
                    self.close_session_by_key_inner(key).await;
                }
            }
            // 从历史记录恢复时：仅当未因活跃参数变更触发重建、Agent 声明支持 `loadSession`、
            // 且落盘的 `cwd` / `permission_mode` / `allow_web` 与当前配置完全一致时，才调用 `session/load` 原生续聊。
            // 此时尚未挂载 `attach_turn_sink`，Agent 回放的旧消息通知会被丢弃，不会污染本轮输出。
            // 若条件不满足或加载失败，自动回退 `session/new` 并携带 `<conversation_history>` 多轮上下文。
            let loaded = if !had_mismatched_active && init.supports_load_session {
                if let Some(resume) = input.resume_session.as_ref().filter(|r| {
                    !r.session_id.trim().is_empty()
                        && r.cwd == cwd_str
                        && r.permission_mode == input.permission_mode
                        && r.allow_web == input.allow_web
                }) {
                    let saved_sid = resume.session_id.trim();
                    match worker
                        .conn
                        .request(
                            "session/load",
                            json!({
                                "sessionId": saved_sid,
                                "cwd": cwd_str,
                                "mcpServers": [],
                            }),
                            SESSION_NEW_TIMEOUT,
                        )
                        .await
                    {
                        Ok(val) => {
                            let mut meta = parse_load_session_result(saved_sid.to_string(), &val);
                            hydrate_session_meta_from_snapshot(&mut meta, profile);
                            Some((saved_sid.to_string(), meta))
                        }
                        Err(_) => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((sid, meta)) = loaded {
                (sid, meta, false)
            } else {
                let new_params = build_new_session_params(
                    &cwd_str,
                    Some(&input.system_prompt),
                    &init,
                    preset,
                    input.permission_mode,
                );
                let session_val = worker
                    .conn
                    .request("session/new", new_params, SESSION_NEW_TIMEOUT)
                    .await?;
                let parsed = parse_new_session_result(&session_val)?;
                (parsed.session_id.clone(), parsed, true)
            }
        };

        // 同步模型、思考档位与权限模式。
        apply_session_options(
            &worker.conn,
            &session_id,
            &session_meta,
            &input.model,
            &input.reasoning_effort,
            input.permission_mode,
        )
        .await;

        // 组装本轮 prompt 文本：若 Agent 不支持 systemPrompt 或首次新建需附带上下文，把系统提示显式包裹进首轮文本。
        let prompt_text = build_effective_user_prompt(
            &input.system_prompt,
            &input.history_prefix,
            &input.user_prompt,
            is_fresh_session,
            init.supports_system_prompt_append || init.supports_system_prompt_override,
            input.permission_mode,
        );
        let blocks = if init.supports_image {
            build_prompt_blocks(&prompt_text, &input.images)
        } else {
            build_prompt_blocks(&prompt_text, &[])
        };

        let (mut event_rx, _sink_guard) = worker.conn.attach_turn_sink(session_id.clone());
        let conn_for_prompt = worker.conn.clone();
        let sid_for_prompt = session_id.clone();
        let prompt_future = tokio::spawn(async move {
            conn_for_prompt
                .request(
                    "session/prompt",
                    json!({
                        "sessionId": sid_for_prompt,
                        "prompt": blocks,
                    }),
                    PROMPT_TIMEOUT,
                )
                .await
        });
        let mut drop_guard = PromptTurnDropGuard {
            abort_handle: prompt_future.abort_handle(),
            conn: worker.conn.clone(),
            disarmed: false,
        };
        tokio::pin!(prompt_future);
        let cancel_deadline = tokio::time::sleep(CANCEL_GRACE);
        tokio::pin!(cancel_deadline);

        let mut output = String::new();
        let mut reasoning = String::new();
        let mut cancelled = false;
        let mut force_killed = false;
        let mut event_rx_open = true;
        let mut prompt_result: Option<Result<serde_json::Value, String>> = None;

        while prompt_result.is_none() {
            tokio::select! {
                _ = cancellation.cancelled(), if !cancelled => {
                    cancelled = true;
                    cancel_deadline
                        .as_mut()
                        .reset(tokio::time::Instant::now() + CANCEL_GRACE);
                    let _ = worker.conn.notify("session/cancel", json!({ "sessionId": session_id })).await;
                }
                _ = &mut cancel_deadline, if cancelled => {
                    force_killed = true;
                    drop_guard.abort_and_kill();
                    prompt_result = Some(Err("大语言模型请求已取消".into()));
                }
                maybe_ev = event_rx.recv(), if event_rx_open => {
                    let Some(ev) = maybe_ev else {
                        event_rx_open = false;
                        continue;
                    };
                    worker.touch();
                    match ev {
                        IncomingTurnEvent::Stream(stream_ev) => {
                            match &stream_ev {
                                AcpStreamEvent::TextDelta(delta) => output.push_str(delta),
                                AcpStreamEvent::ThoughtDelta(delta) => reasoning.push_str(delta),
                                AcpStreamEvent::ToolStep(_) => {}
                            }
                            on_event(stream_ev);
                        }
                        IncomingTurnEvent::Permission { request, reply } => {
                            if !input.allow_web && request.tool_kind == "fetch" {
                                let _ = reply.send(build_permission_response(&request.options, false, false));
                                continue;
                            }
                            match input.permission_mode {
                                AcpPermissionMode::NoTools => {
                                    let _ = reply.send(build_permission_response(&request.options, false, false));
                                }
                                AcpPermissionMode::Bypass => {
                                    let _ = reply.send(build_permission_response(&request.options, true, false));
                                }
                                AcpPermissionMode::Conservative | AcpPermissionMode::Auto => {
                                    if should_auto_allow(
                                        input.permission_mode,
                                        &request,
                                        input.allow_web,
                                    ) {
                                        let _ = reply.send(build_permission_response(&request.options, true, false));
                                    } else {
                                        let (decision_tx, decision_rx) = oneshot::channel();
                                        let request_id = format!("acp-perm-{}", uuid::Uuid::new_v4());
                                        let options = request.options.clone();
                                        let cancel_clone = cancellation.clone();
                                        on_permission(AcpPermissionPrompt {
                                            request_id,
                                            title: request.title,
                                            detail: request.detail,
                                            decision: decision_tx,
                                        });
                                        tokio::spawn(async move {
                                            let response = tokio::select! {
                                                _ = cancel_clone.cancelled() => {
                                                    build_permission_response(&options, false, true)
                                                }
                                                res = decision_rx => match res {
                                                    Ok(allow) => build_permission_response(&options, allow, false),
                                                    Err(_) => build_permission_response(&options, false, true),
                                                }
                                            };
                                            let _ = reply.send(response);
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                join_res = &mut prompt_future => {
                    drop_guard.disarm();
                    prompt_result = Some(
                        join_res
                            .map_err(|error| format!("ACP 响应任务异常：{error}"))
                            .and_then(|inner| inner),
                    );
                }
            }
        }

        if force_killed {
            if let Ok(mut map) = self.workers.lock() {
                map.remove(&worker_key);
            }
            if let Ok(mut sessions) = self.sessions.lock() {
                sessions.retain(|_, s| s.worker_key != worker_key);
            }
        }

        // 排空管道里紧随其后已经到达的最后几条 chunk。
        while let Ok(ev) = event_rx.try_recv() {
            if let IncomingTurnEvent::Stream(stream_ev) = ev {
                match &stream_ev {
                    AcpStreamEvent::TextDelta(delta) => output.push_str(delta),
                    AcpStreamEvent::ThoughtDelta(delta) => reasoning.push_str(delta),
                    AcpStreamEvent::ToolStep(_) => {}
                }
                on_event(stream_ev);
            }
        }
        worker.touch();

        let response = prompt_result.unwrap_or_else(|| Err("ACP 请求未返回结果".into()));

        // 会话收尾：成功的可复用会话记录绑定；失败/取消清掉旧绑定并关闭会话；一次性任务直接关闭。
        if let Some(reuse_key) = input.reuse_session_key {
            if response.is_ok() && !cancelled && worker.conn.is_alive() {
                if let Ok(mut map) = self.sessions.lock() {
                    map.insert(
                        reuse_key,
                        ReusableSession {
                            worker_key,
                            session_id: session_id.clone(),
                            permission_mode: input.permission_mode,
                            allow_web: input.allow_web,
                            cwd: cwd_str.clone(),
                            meta: session_meta,
                        },
                    );
                }
            } else {
                if let Ok(mut map) = self.sessions.lock() {
                    map.remove(&reuse_key);
                }
                if worker.conn.is_alive() && init.supports_close {
                    let _ = worker
                        .conn
                        .request(
                            "session/close",
                            json!({ "sessionId": session_id }),
                            CONFIG_TIMEOUT,
                        )
                        .await;
                }
            }
        } else if worker.conn.is_alive() && init.supports_close {
            let _ = worker
                .conn
                .request(
                    "session/close",
                    json!({ "sessionId": session_id }),
                    CONFIG_TIMEOUT,
                )
                .await;
        }

        if cancelled {
            return Err("大语言模型请求已取消".into());
        }

        let value = response?;
        let stop_reason = value
            .get("stopReason")
            .and_then(|v| v.as_str())
            .unwrap_or("end_turn")
            .to_string();

        Ok(AcpPromptResult {
            output,
            reasoning,
            stop_reason,
            session_id,
            cwd: cwd_str,
        })
    }

    async fn close_session_by_key_inner(&self, key: &str) {
        let removed = self.sessions.lock().ok().and_then(|mut map| map.remove(key));
        let Some(entry) = removed else {
            return;
        };
        let worker = self
            .workers
            .lock()
            .ok()
            .and_then(|map| map.get(&entry.worker_key).cloned());
        if let Some(worker) = worker {
            if worker.conn.is_alive() && worker.conn.init_info().supports_close {
                let _ = worker
                    .conn
                    .request(
                        "session/close",
                        json!({ "sessionId": entry.session_id }),
                        Duration::from_secs(5),
                    )
                    .await;
            }
        }
    }

    pub fn close_session_by_key(&self, key: &str) {
        let removed = self.sessions.lock().ok().and_then(|mut map| map.remove(key));
        let Some(entry) = removed else {
            return;
        };
        let worker = self
            .workers
            .lock()
            .ok()
            .and_then(|map| map.get(&entry.worker_key).cloned());
        if let Some(worker) = worker {
            if worker.conn.is_alive() && worker.conn.init_info().supports_close {
                // 在 worker 轮次锁内串行发送 `session/close`，避免与紧随其后的 `session/load` 乱序竞态。
                tauri::async_runtime::spawn(async move {
                    let _guard = worker.turn_lock.lock().await;
                    if worker.conn.is_alive() {
                        let _ = worker
                            .conn
                            .request(
                                "session/close",
                                json!({ "sessionId": entry.session_id }),
                                Duration::from_secs(5),
                            )
                            .await;
                    }
                });
            }
        }
    }

    /// 配置变更或删除供应商时清理对应常驻子进程与绑定会话。
    pub fn invalidate_provider(&self, provider_id: &str) {
        for worker in self.take_provider_workers(provider_id) {
            worker.conn.kill_nonblocking();
        }
    }

    /// 同步终止该供应商的全部子进程树（用于短命探测进程退出前，避免异步杀树线程被截断泄漏孤儿孙进程）。
    pub fn invalidate_provider_blocking(&self, provider_id: &str) {
        for worker in self.take_provider_workers(provider_id) {
            worker.conn.kill_immediately();
        }
    }

    fn take_provider_workers(&self, provider_id: &str) -> Vec<Arc<PooledWorker>> {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|_, s| s.worker_key.provider_id != provider_id);
        }
        self.workers
            .lock()
            .ok()
            .map(|mut map| {
                let keys: Vec<WorkerKey> = map
                    .keys()
                    .filter(|k| k.provider_id == provider_id)
                    .cloned()
                    .collect();
                keys.into_iter().filter_map(|k| map.remove(&k)).collect()
            })
            .unwrap_or_default()
    }

    /// 更新常驻保活开关，不打断进行中的轮次；关闭后在空闲回收时自动退出。
    pub fn set_provider_keep_loaded(&self, provider_id: &str, keep_loaded: bool) {
        if let Ok(map) = self.workers.lock() {
            for (key, worker) in map.iter() {
                if key.provider_id == provider_id {
                    worker.keep_loaded.store(keep_loaded, Ordering::Relaxed);
                }
            }
        }
    }

    /// 供空闲回收钩子调用：仅释放未开启 `keep_loaded`、无进行中轮次且空闲超过阈值的子进程。
    pub fn reclaim_idle(&self) {
        let victims: Vec<(WorkerKey, Arc<PooledWorker>)> = self
            .workers
            .lock()
            .ok()
            .map(|mut map| {
                let stale: Vec<WorkerKey> = map
                    .iter()
                    .filter(|(_, w)| {
                        !w.conn.is_alive()
                            || (!w.keep_loaded.load(Ordering::Relaxed)
                                && w.in_flight.load(Ordering::Acquire) == 0
                                && w.idle_for() >= IDLE_LINGER)
                    })
                    .map(|(k, _)| k.clone())
                    .collect();
                stale
                    .into_iter()
                    .filter_map(|k| map.remove(&k).map(|w| (k, w)))
                    .collect()
            })
            .unwrap_or_default();
        if victims.is_empty() {
            return;
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|_, s| !victims.iter().any(|(k, _)| *k == s.worker_key));
        }
        for (_, worker) in victims {
            tauri::async_runtime::spawn(async move {
                worker.conn.shutdown().await;
            });
        }
    }

    pub fn shutdown_all(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear();
        }
        let victims: Vec<Arc<PooledWorker>> = self
            .workers
            .lock()
            .ok()
            .map(|mut map| map.drain().map(|(_, w)| w).collect())
            .unwrap_or_default();
        for worker in victims {
            worker.conn.kill_nonblocking();
        }
    }

    /// 同步终止全部 ACP 子进程树，供短命/独立常驻 worker 退出前确保不泄漏孙进程。
    pub fn shutdown_all_blocking(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear();
        }
        let victims: Vec<Arc<PooledWorker>> = self
            .workers
            .lock()
            .ok()
            .map(|mut map| map.drain().map(|(_, w)| w).collect())
            .unwrap_or_default();
        for worker in victims {
            worker.conn.kill_immediately();
        }
    }
}

/// `session/load` 返回空对象 `{}` 时，从已探测落盘的 `acpSnapshot` 补齐配置 ID、思考档位与权限模式列表，
/// 避免 `apply_session_options` 跳过思考/模式同步或误走 legacy `session/set_model`。
fn hydrate_session_meta_from_snapshot(meta: &mut ParsedSession, profile: &ProviderProfile) {
    let Some(snapshot_val) = profile.config.get("acpSnapshot") else {
        return;
    };
    let Ok(snapshot) = serde_json::from_value::<AcpAgentSnapshot>(snapshot_val.clone()) else {
        return;
    };
    if meta.model_config_id.is_none() {
        meta.model_config_id = snapshot.model_config_id;
    }
    if meta.reasoning_config_id.is_none() {
        meta.reasoning_config_id = snapshot.reasoning_config_id;
    }
    if meta.mode_config_id.is_none() {
        meta.mode_config_id = snapshot.mode_config_id;
    }
    if meta.available_reasoning_values.is_empty() {
        meta.available_reasoning_values = snapshot.available_reasoning_values;
    }
    if meta.available_modes.is_empty() {
        meta.available_modes = snapshot.available_modes;
    }
    if meta.model_reasoning.is_empty() {
        meta.model_reasoning = snapshot.model_reasoning;
    }
}

async fn apply_session_options(
    conn: &AcpConnection,
    session_id: &str,
    meta: &ParsedSession,
    model: &str,
    reasoning_effort: &str,
    permission_mode: AcpPermissionMode,
) {
    let model = model.trim();
    let mut live_reasoning_config_id = meta.reasoning_config_id.clone();
    let mut live_reasoning_values = meta.available_reasoning_values.clone();
    let mut resolved_via_legacy_variant = false;

    if !model.is_empty() {
        if let Some(config_id) = meta.model_config_id.as_deref() {
            if let Ok(resp) = conn
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": model,
                    }),
                    CONFIG_TIMEOUT,
                )
                .await
            {
                if let Some(opts) = resp.get("configOptions").and_then(|v| v.as_array()) {
                    let cfg = parse_config_options(opts);
                    live_reasoning_config_id = cfg.reasoning_config_id;
                    live_reasoning_values = cfg
                        .reasoning_options
                        .into_iter()
                        .map(|o| o.value)
                        .collect();
                }
            }
        } else {
            // 无 `configOptions` 的 legacy Agent：若有按思考档位折叠出的 variant 映射，还原回对应 wire modelId。
            let wire_model = meta
                .model_reasoning
                .get(model)
                .filter(|m| !m.legacy_variant_models.is_empty())
                .and_then(|m| {
                    let available: Vec<String> =
                        m.options.iter().map(|o| o.value.clone()).collect();
                    let eff = match_reasoning_option(reasoning_effort, &available)
                        .or_else(|| m.default_value.clone())?;
                    m.legacy_variant_models.get(&eff).cloned()
                });
            let target_model = if let Some(mapped) = wire_model {
                resolved_via_legacy_variant = true;
                mapped
            } else {
                model.to_string()
            };
            let _ = conn
                .request(
                    "session/set_model",
                    json!({
                        "sessionId": session_id,
                        "modelId": target_model,
                    }),
                    CONFIG_TIMEOUT,
                )
                .await;
        }
    }

    if !resolved_via_legacy_variant {
        if let (Some(config_id), Some(value)) = (
            live_reasoning_config_id.as_deref(),
            match_reasoning_option(reasoning_effort, &live_reasoning_values),
        ) {
            let _ = conn
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": value,
                    }),
                    CONFIG_TIMEOUT,
                )
                .await;
        }
    }

    if let Some(mode_id) = match_mode_option(permission_mode, &meta.available_modes) {
        if let Some(config_id) = meta.mode_config_id.as_deref() {
            let _ = conn
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": mode_id,
                    }),
                    CONFIG_TIMEOUT,
                )
                .await;
        } else {
            let _ = conn
                .request(
                    "session/set_mode",
                    json!({
                        "sessionId": session_id,
                        "modeId": mode_id,
                    }),
                    CONFIG_TIMEOUT,
                )
                .await;
        }
    }
}

fn build_effective_user_prompt(
    system_prompt: &str,
    history_prefix: &str,
    user_prompt: &str,
    is_fresh_session: bool,
    sent_system_prompt_in_header: bool,
    permission_mode: AcpPermissionMode,
) -> String {
    let mut parts = Vec::new();
    let sys = system_prompt.trim();
    if is_fresh_session && !sys.is_empty() && !sent_system_prompt_in_header {
        parts.push(format!("<instructions>\n{sys}\n</instructions>"));
    }
    if is_fresh_session && permission_mode == AcpPermissionMode::NoTools {
        parts.push(
            "请直接完成本次文本处理，不要调用任何文件、终端或外部工具，不要添加开场白或额外解释。"
                .to_string(),
        );
    }
    let hist = history_prefix.trim();
    if is_fresh_session && !hist.is_empty() {
        parts.push(format!(
            "以下是本次对话此前已完成的问答记录，请基于这些上下文继续回答用户的最新问题：\n{hist}"
        ));
    }
    parts.push(user_prompt.to_string());
    parts.join("\n\n")
}

/// 对路径做前缀剥离（`\\?\` / `\\.\`）与词法 `..` / `.` 归约，避免通过相对段绕过敏感系统目录拦截。
fn normalize_lexical_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let mut s = trimmed.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/UNC/").or_else(|| s.strip_prefix("//?/unc/")) {
        s = format!("//{rest}");
    } else if let Some(rest) = s.strip_prefix("//?/").or_else(|| s.strip_prefix("//./")) {
        s = rest.to_string();
    }
    let lower = s.to_ascii_lowercase();
    let (prefix, rest) = if lower.len() >= 2 && lower.as_bytes()[0].is_ascii_alphabetic() && lower.as_bytes()[1] == b':' {
        let rest = lower[2..].trim_start_matches('/');
        (format!("{}:/", &lower[..1]), rest)
    } else if lower.starts_with('/') {
        ("/".to_string(), lower.trim_start_matches('/'))
    } else {
        (String::new(), lower.as_str())
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    format!("{prefix}{}", stack.join("/"))
}

fn path_matches_sensitive_root(normalized: &str, root: &str) -> bool {
    normalized == root
        || normalized
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_sensitive_system_path(raw: &str) -> bool {
    let norm = normalize_lexical_path(raw);
    if norm.is_empty() {
        return false;
    }
    const WIN_SENSITIVE: &[&str] = &[
        "c:/windows",
        "c:/program files",
        "c:/program files (x86)",
        "c:/programdata/microsoft",
    ];
    if WIN_SENSITIVE
        .iter()
        .any(|root| path_matches_sensitive_root(&norm, root))
    {
        return true;
    }
    const POSIX_SENSITIVE: &[&str] = &[
        "/system",
        "/usr",
        "/etc",
        "/bin",
        "/sbin",
        "/private/etc",
        "/library/launchdaemons",
    ];
    POSIX_SENSITIVE
        .iter()
        .any(|root| path_matches_sensitive_root(&norm, root))
}

fn has_command_verb(compact: &str, verb: &str) -> bool {
    let needle = format!("{verb} ");
    compact.starts_with(&needle)
        || compact.contains(&format!("&& {needle}"))
        || compact.contains(&format!("|| {needle}"))
        || compact.contains(&format!("; {needle}"))
        || compact.contains(&format!("| {needle}"))
}

fn is_destructive_command(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    // 统一空白，便于可靠识别带参数的高危命令。
    let compact = lower.split_whitespace().collect::<Vec<_>>().join(" ");

    // 1. 删除文件/目录、格式化与磁盘破坏
    const DESTRUCTIVE_PATTERNS: &[&str] = &[
        "rm -rf",
        "rm -fr",
        "rm -r ",
        "rm --recursive",
        "rm -recurse",
        "rmdir /s",
        "rd /s",
        "del /f",
        "del /s",
        "del /q",
        "erase /",
        "remove-item",
        "format ",
        "diskpart",
        "mkfs",
        "dd if=",
        "shred ",
        "truncate ",
        // 2. 系统电源、注册表、权限篡改、进程强杀
        "shutdown",
        "reboot",
        "reg delete",
        "reg add",
        "bcdedit",
        "icacls ",
        "takeown ",
        "chmod -r 777",
        "chown -r ",
        "sudo ",
        "runas ",
        "net user",
        "sc delete",
        "taskkill",
        "stop-process",
        "kill -9",
        "killall ",
        // 3. 不可逆 Git / 发布 / 删库操作
        "git push --force",
        "git push -f",
        "git reset --hard",
        "git clean -f",
        "git clean -fd",
        "git clean -fx",
        "git checkout -- .",
        "git branch -d",
        "npm publish",
        "cargo publish",
        "drop table",
        "drop database",
        "truncate table",
        // 4. 远程管道执行
        "| sh",
        "| bash",
        "| zsh",
        "| pwsh",
        "| powershell",
        "invoke-expression",
        "iex ",
        "iex(",
    ];
    if DESTRUCTIVE_PATTERNS.iter().any(|pat| compact.contains(pat)) {
        return true;
    }
    if (compact.contains("find ") && compact.contains(" -delete"))
        || (compact.contains("xargs ") && (compact.contains(" rm ") || compact.ends_with(" rm")))
    {
        return true;
    }
    // 独立的删除命令（含完整路径、PowerShell `ri` 别名、Windows `del` / `erase`）。
    ["rm", "/bin/rm", "/usr/bin/rm", "del", "erase", "ri"]
        .iter()
        .any(|verb| has_command_verb(&compact, verb))
}

fn should_auto_allow(
    mode: AcpPermissionMode,
    request: &ParsedPermissionRequest,
    allow_web: bool,
) -> bool {
    let kind = request.tool_kind.as_str();
    match mode {
        AcpPermissionMode::NoTools => false,
        AcpPermissionMode::Bypass => true,
        AcpPermissionMode::Conservative => {
            matches!(kind, "read" | "search" | "think") || (allow_web && kind == "fetch")
        }
        AcpPermissionMode::Auto => {
            if kind == "delete" {
                return false;
            }
            if matches!(kind, "read" | "search" | "think") || (allow_web && kind == "fetch") {
                return true;
            }
            if matches!(kind, "edit" | "move") {
                // 未解析出具体目标路径时绝不盲目放行，交由用户审批。
                let detail = request.detail.trim();
                if detail.is_empty() {
                    return false;
                }
                return !detail
                    .split('\n')
                    .any(|part| is_sensitive_system_path(part));
            }
            if kind == "execute" {
                // 未解析出具体命令行时绝不盲目放行；有明确命令行时放行常规非破坏性操作。
                let detail = request.detail.trim();
                if detail.is_empty() {
                    return false;
                }
                return !is_destructive_command(detail) && !is_destructive_command(&request.title);
            }
            // 未知 tool_kind 保守交由用户审批。
            false
        }
    }
}

fn describe_auth_methods(preset: AcpPresetId, methods: &[String]) -> String {
    match preset {
        AcpPresetId::Codex => {
            if methods.iter().any(|m| m.contains("chat-gpt")) {
                crate::i18n::tr3(
                    "支持 ChatGPT 订阅与 API Key（由本机 Codex 管理）",
                    "支援 ChatGPT 訂閱與 API Key（由本機 Codex 管理）",
                    "Supports ChatGPT subscription and API key via local Codex CLI.",
                )
                .into()
            } else {
                crate::i18n::tr3(
                    "由本机 Codex CLI 管理认证",
                    "由本機 Codex CLI 管理認證",
                    "Authentication managed by local Codex CLI.",
                )
                .into()
            }
        }
        AcpPresetId::Antigravity => crate::i18n::tr3(
            "支持 Google 账号与 Gemini API Key（由本机 agy 管理）",
            "支援 Google 帳號與 Gemini API Key（由本機 agy 管理）",
            "Supports Google account and Gemini API key via local agy CLI.",
        )
        .into(),
        AcpPresetId::Claude => crate::i18n::tr3(
            "由本机 Claude Code 管理认证（建议 API Key 或遵循官方本机登录）",
            "由本機 Claude Code 管理認證（建議 API Key 或遵循官方本機登入）",
            "Authentication managed by local Claude Code CLI.",
        )
        .into(),
        AcpPresetId::Custom => {
            if methods.is_empty() {
                crate::i18n::tr3(
                    "由目标 Agent 自行管理认证",
                    "由目標 Agent 自行管理認證",
                    "Authentication managed by the target Agent.",
                )
                .into()
            } else {
                format!(
                    "{}{}",
                    crate::i18n::tr3("支持认证方式：", "支援認證方式：", "Auth methods: "),
                    methods.join(" / ")
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::acp::presets::resolve_executable;

    /// 使用本机 Node.js 运行一个最小 Mock ACP v1 Server，端到端验证 stdio 握手、
    /// 模型发现、流式文本+思考、图片块透传、工具步骤、权限审批与会话复用。
    #[tokio::test]
    async fn mock_acp_server_round_trip_probe_stream_and_permission() {
        let Some(node) = resolve_executable("node") else {
            return;
        };
        let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
let sessSeq = 0;
let currentModel = 'mock-fast';
let currentEffort = 'low';
let currentMode = 'default';
const pendingPerms = new Map();
let permId = 1000;
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
rl.on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (!msg.method && msg.id && pendingPerms.has(msg.id)) {
    const fn = pendingPerms.get(msg.id);
    pendingPerms.delete(msg.id);
    fn(msg.result);
    return;
  }
  const { id, method, params } = msg;
  if (method === 'initialize') {
    send({ jsonrpc: '2.0', id, result: {
      protocolVersion: 1,
      agentInfo: { name: 'mock-acp', title: 'Mock ACP', version: '1.0.0' },
      agentCapabilities: {
        promptCapabilities: { image: true, audio: false },
        sessionCapabilities: { close: {}, systemPrompt: { mode: { override: {} } } }
      },
      authMethods: [{ id: 'mock-auth' }]
    }});
  } else if (method === 'session/new') {
    sessSeq += 1;
    send({ jsonrpc: '2.0', id, result: {
      sessionId: 'mock-sess-' + sessSeq,
      configOptions: [
        { id: 'model', name: 'Model', category: 'model', type: 'select', currentValue: currentModel,
          options: [{ value: 'mock-fast', name: 'Mock Fast' }, { value: 'mock-pro', name: 'Mock Pro' }] },
        { id: 'thought_level', name: 'Thinking', category: 'thought_level', type: 'select', currentValue: currentEffort,
          options: [{ value: 'none', name: 'None' }, { value: 'low', name: 'Low' }, { value: 'high', name: 'High' }] },
        { id: 'mode', name: 'Mode', category: 'mode', type: 'select', currentValue: currentMode,
          options: [{ value: 'default', name: 'Default' }, { value: 'auto', name: 'Auto' }, { value: 'bypass', name: 'Bypass' }] }
      ]
    }});
  } else if (method === 'session/set_config_option') {
    if (params.configId === 'model') currentModel = params.value;
    if (params.configId === 'thought_level') currentEffort = params.value;
    if (params.configId === 'mode') currentMode = params.value;
    send({ jsonrpc: '2.0', id, result: {} });
  } else if (method === 'session/prompt') {
    const hasImg = (params.prompt || []).some(b => b.type === 'image');
    send({ jsonrpc: '2.0', method: 'session/update', params: {
      sessionId: params.sessionId,
      update: { sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'thinking:' + currentEffort } }
    }});
    send({ jsonrpc: '2.0', method: 'session/update', params: {
      sessionId: params.sessionId,
      update: { sessionUpdate: 'tool_call', toolCallId: 'tc-1', title: '编辑 config.json', status: 'in_progress' }
    }});
    const pid = ++permId;
    pendingPerms.set(pid, (res) => {
      const approved = res && res.outcome && res.outcome.optionId === 'allow-1';
      send({ jsonrpc: '2.0', method: 'session/update', params: {
        sessionId: params.sessionId,
        update: { sessionUpdate: 'agent_message_chunk', content: {
          type: 'text',
          text: `model=${currentModel};img=${hasImg};approved=${approved};sess=${params.sessionId}`
        }}
      }});
      send({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } });
    });
    send({ jsonrpc: '2.0', id: pid, method: 'session/request_permission', params: {
      sessionId: params.sessionId,
      toolCall: { toolCallId: 'tc-1', title: '编辑 config.json', rawInput: { path: 'config.json' } },
      options: [
        { optionId: 'allow-1', name: 'Allow once', kind: 'allow_once' },
        { optionId: 'deny-1', name: 'Reject once', kind: 'reject_once' }
      ]
    }});
  } else if (method === 'session/close') {
    send({ jsonrpc: '2.0', id, result: {} });
  } else if (id !== undefined) {
    send({ jsonrpc: '2.0', id, result: {} });
  }
});
"#;
        let profile = ProviderProfile {
            keep_loaded: true,
            id: "acp-mock-test".into(),
            kind: "acp:custom".into(),
            display_name: "Mock ACP".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "command": node.to_string_lossy().to_string(),
                "args": ["-e", script],
            }),
            config_fields: vec![],
            actions: vec![],
        };

        let runtime = AcpRuntime::default();
        let probe = runtime.probe_profile(&profile).await.unwrap();
        assert!(probe.snapshot.ready);
        assert!(probe.snapshot.supports_image);
        assert_eq!(probe.models.len(), 2);

        // 1. 保守模式 + 图片 + 审批通过 + 会话复用
        let mut saw_step = false;
        let mut saw_perm_title = String::new();
        let result = runtime
            .run_prompt(
                &profile,
                AcpPromptInput {
                    system_prompt: "sys".into(),
                    user_prompt: "hi".into(),
                    images: vec![AcpImageInput {
                        mime_type: "image/png".into(),
                        base64_data: "QUJD".into(),
                    }],
                    history_prefix: String::new(),
                    model: "mock-pro".into(),
                    reasoning_effort: "high".into(),
                    permission_mode: AcpPermissionMode::Conservative,
                    allow_web: true,
                    workspace_dir: None,
                    reuse_session_key: Some("ask-1".into()),
                    resume_session: None,
                },
                CancellationToken::new(),
                |ev| {
                    if let AcpStreamEvent::ToolStep(step) = ev {
                        saw_step = step.title.contains("config.json");
                    }
                },
                |perm| {
                    saw_perm_title = perm.title;
                    let _ = perm.decision.send(true);
                },
            )
            .await
            .unwrap();
        assert!(saw_step);
        assert_eq!(saw_perm_title, "编辑 config.json");
        assert_eq!(result.reasoning, "thinking:high");
        assert_eq!(result.session_id, "mock-sess-2");
        assert!(!result.cwd.is_empty());
        assert!(result.output.contains("model=mock-pro;img=true;approved=true;sess=mock-sess-2"));

        // 2. 同 key 第二轮复用同一 session，但 NoTools 自动拒绝权限
        let result2 = runtime
            .run_prompt(
                &profile,
                AcpPromptInput {
                    system_prompt: "sys".into(),
                    user_prompt: "polish".into(),
                    images: vec![],
                    history_prefix: String::new(),
                    model: "mock-fast".into(),
                    reasoning_effort: "zero".into(),
                    permission_mode: AcpPermissionMode::NoTools,
                    allow_web: false,
                    workspace_dir: None,
                    reuse_session_key: None,
                    resume_session: None,
                },
                CancellationToken::new(),
                |_| {},
                |_| panic!("NoTools 模式不应触发交互审批回调"),
            )
            .await
            .unwrap();
        assert_eq!(result2.reasoning, "thinking:none");
        assert!(result2.output.contains("approved=false"));

        runtime.shutdown_all();
    }

    #[tokio::test]
    async fn session_load_resumes_without_replay_pollution_and_falls_back_on_mismatch_or_error() {
        let Some(node) = resolve_executable("node") else {
            return;
        };
        let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
let sessSeq = 0;
let currentModel = 'mock-fast';
let currentEffort = 'low';
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
rl.on('line', (line) => {
  if (!line.trim()) return;
  const { id, method, params } = JSON.parse(line);
  if (method === 'initialize') {
    send({ jsonrpc: '2.0', id, result: {
      protocolVersion: 1,
      agentInfo: { name: 'mock-load', version: '1.0.0' },
      agentCapabilities: { loadSession: true, promptCapabilities: { image: false } }
    }});
  } else if (method === 'session/load') {
    if (params.sessionId === 'saved-ok') {
      // 模拟规范：session/load 期间回放历史消息，不应污染后续新轮次输出。
      send({ jsonrpc: '2.0', method: 'session/update', params: {
        sessionId: params.sessionId,
        update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'REPLAY_OLD_TURN' } }
      }});
      send({ jsonrpc: '2.0', id, result: {} });
    } else {
      send({ jsonrpc: '2.0', id, error: { code: -32004, message: 'session expired' } });
    }
  } else if (method === 'session/new') {
    sessSeq += 1;
    send({ jsonrpc: '2.0', id, result: {
      sessionId: 'fresh-' + sessSeq,
      configOptions: [
        { id: 'model', category: 'model', type: 'select', currentValue: currentModel,
          options: [{ value: 'mock-fast', name: 'Fast' }, { value: 'mock-pro', name: 'Pro' }] },
        { id: 'thought_level', category: 'thought_level', type: 'select', currentValue: currentEffort,
          options: [{ value: 'low', name: 'Low' }, { value: 'high', name: 'High' }] }
      ]
    }});
  } else if (method === 'session/set_config_option') {
    if (params.configId === 'model') currentModel = params.value;
    if (params.configId === 'thought_level') currentEffort = params.value;
    send({ jsonrpc: '2.0', id, result: {} });
  } else if (method === 'session/prompt') {
    const text = (params.prompt || []).map(b => b.text || '').join('');
    send({ jsonrpc: '2.0', method: 'session/update', params: {
      sessionId: params.sessionId,
      update: { sessionUpdate: 'agent_message_chunk', content: {
        type: 'text',
        text: `sid=${params.sessionId};model=${currentModel};effort=${currentEffort};hasHist=${text.includes('<conversation_history>')}`
      }}
    }});
    send({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } });
  } else if (id !== undefined) {
    send({ jsonrpc: '2.0', id, result: {} });
  }
});
"#;
        let mut profile = ProviderProfile {
            keep_loaded: true,
            id: "acp-load-test".into(),
            kind: "acp:custom".into(),
            display_name: "Mock Load ACP".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "command": node.to_string_lossy().to_string(),
                "args": ["-e", script],
            }),
            config_fields: vec![],
            actions: vec![],
        };
        let runtime = AcpRuntime::default();
        let probe = runtime.probe_profile(&profile).await.unwrap();
        crate::providers::acp::apply_probe_to_profile(&mut profile, &probe).unwrap();
        let sandbox_cwd = AcpRuntime::sandbox_dir()
            .unwrap()
            .to_string_lossy()
            .to_string();

        // 1. 条件完全匹配时通过 session/load 原生续聊：忽略回放、沿用 snapshot 补齐的 model/effort、不重复注历史。
        let loaded = runtime
            .run_prompt(
                &profile,
                AcpPromptInput {
                    system_prompt: "sys".into(),
                    user_prompt: "追问 1".into(),
                    images: vec![],
                    history_prefix: "<conversation_history>old</conversation_history>".into(),
                    model: "mock-pro".into(),
                    reasoning_effort: "high".into(),
                    permission_mode: AcpPermissionMode::Auto,
                    allow_web: true,
                    workspace_dir: None,
                    reuse_session_key: Some("hist-1".into()),
                    resume_session: Some(AcpResumeSession {
                        session_id: "saved-ok".into(),
                        cwd: sandbox_cwd.clone(),
                        permission_mode: AcpPermissionMode::Auto,
                        allow_web: true,
                    }),
                },
                CancellationToken::new(),
                |_| {},
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(loaded.session_id, "saved-ok");
        assert!(!loaded.output.contains("REPLAY_OLD_TURN"));
        assert!(loaded.output.contains("sid=saved-ok;model=mock-pro;effort=high;hasHist=false"));

        // 2. 权限模式不匹配时禁止 session/load，直接新建会话并携带 <conversation_history>。
        let mismatch = runtime
            .run_prompt(
                &profile,
                AcpPromptInput {
                    system_prompt: "sys".into(),
                    user_prompt: "追问 2".into(),
                    images: vec![],
                    history_prefix: "<conversation_history>old</conversation_history>".into(),
                    model: "mock-fast".into(),
                    reasoning_effort: "low".into(),
                    permission_mode: AcpPermissionMode::NoTools,
                    allow_web: false,
                    workspace_dir: None,
                    reuse_session_key: Some("hist-2".into()),
                    resume_session: Some(AcpResumeSession {
                        session_id: "saved-ok".into(),
                        cwd: sandbox_cwd.clone(),
                        permission_mode: AcpPermissionMode::Auto,
                        allow_web: true,
                    }),
                },
                CancellationToken::new(),
                |_| {},
                |_| {},
            )
            .await
            .unwrap();
        assert!(mismatch.session_id.starts_with("fresh-"));
        assert!(mismatch.output.contains("hasHist=true"));

        // 3. session/load 报错（如过期）时优雅降级到 session/new 并携带 <conversation_history>。
        let fallback = runtime
            .run_prompt(
                &profile,
                AcpPromptInput {
                    system_prompt: "sys".into(),
                    user_prompt: "追问 3".into(),
                    images: vec![],
                    history_prefix: "<conversation_history>old</conversation_history>".into(),
                    model: "mock-fast".into(),
                    reasoning_effort: "low".into(),
                    permission_mode: AcpPermissionMode::Auto,
                    allow_web: true,
                    workspace_dir: None,
                    reuse_session_key: Some("hist-3".into()),
                    resume_session: Some(AcpResumeSession {
                        session_id: "expired-id".into(),
                        cwd: sandbox_cwd,
                        permission_mode: AcpPermissionMode::Auto,
                        allow_web: true,
                    }),
                },
                CancellationToken::new(),
                |_| {},
                |_| {},
            )
            .await
            .unwrap();
        assert!(fallback.session_id.starts_with("fresh-"));
        assert!(fallback.output.contains("hasHist=true"));

        runtime.shutdown_all();
    }

    #[tokio::test]
    async fn probe_preserves_auth_required_snapshot_on_32000() {
        let Some(node) = resolve_executable("node") else {
            return;
        };
        let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
rl.on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    send({ jsonrpc: '2.0', id: msg.id, result: {
      protocolVersion: 1,
      agentInfo: { name: 'auth-mock', title: 'Auth Mock', version: '0.1.0' },
      agentCapabilities: { promptCapabilities: { image: true } },
      authMethods: [{ id: 'chat-gpt' }]
    }});
  } else if (msg.method === 'session/new') {
    send({ jsonrpc: '2.0', id: msg.id, error: { code: -32000, message: 'Please login' } });
  }
});
"#;
        let profile = ProviderProfile {
            keep_loaded: false,
            id: "acp-auth-test".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "command": node.to_string_lossy().to_string(),
                "args": ["-e", script],
            }),
            config_fields: vec![],
            actions: vec![],
        };
        let runtime = AcpRuntime::default();
        let probe = runtime.probe_profile(&profile).await.unwrap();
        assert!(!probe.snapshot.ready);
        assert!(probe.snapshot.auth_required);
        assert_eq!(probe.snapshot.agent_name, "auth-mock");
        assert!(probe.snapshot.supports_image);
        assert!(probe.models.is_empty());

        let req = |kind: &str, title: &str, detail: &str| ParsedPermissionRequest {
            session_id: "s".into(),
            tool_kind: kind.into(),
            title: title.into(),
            detail: detail.into(),
            options: vec![],
        };
        assert!(should_auto_allow(
            AcpPermissionMode::Conservative,
            &req("read", "Read", "a.txt"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Conservative,
            &req("edit", "Edit", "a.txt"),
            true
        ));
        assert!(should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit", r"C:\Users\example\project\a.txt"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit", r"C:\Windows\System32\drivers\etc\hosts"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("delete", "Delete", "a.txt"),
            true
        ));
        assert!(should_auto_allow(
            AcpPermissionMode::Auto,
            &req(
                "execute",
                "Run script",
                r#"pwsh -NoProfile -File "C:\Users\example\script.ps1" "主题""#
            ),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("execute", "Remove dir", "rm -rf ./dist"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("execute", "Force push", "git push --force origin main"),
            true
        ));
        runtime.shutdown_all();
    }

    #[tokio::test]
    async fn probe_discovers_per_model_thought_levels_and_cleans_legacy_duplicates() {
        let Some(node) = resolve_executable("node") else {
            return;
        };
        let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
function optionsFor(model) {
  const base = [{
    id: 'model', name: 'Model', category: 'model', type: 'select', currentValue: model,
    options: [
      { value: 'gemini-4-neon', name: 'Gemini 4 Neon' },
      { value: 'gemini-pro-orchestrator', name: 'Orchestrator (Carbon)' }
    ]
  }];
  if (model === 'gemini-4-neon') {
    base.push({
      id: 'thought_level', name: 'Thinking Level', category: 'thought_level', type: 'select', currentValue: 'high',
      options: [{ value: 'low', name: 'Low' }, { value: 'medium', name: 'Medium' }, { value: 'high', name: 'High' }, { value: 'xhigh', name: 'Extra' }]
    });
  }
  return base;
}
rl.on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    send({ jsonrpc: '2.0', id: msg.id, result: {
      protocolVersion: 1,
      agentInfo: { name: 'agy-mock', version: '1.5.30' },
      agentCapabilities: { promptCapabilities: { image: true }, sessionCapabilities: { close: {} } }
    }});
  } else if (msg.method === 'session/new') {
    send({ jsonrpc: '2.0', id: msg.id, result: {
      sessionId: 's-1',
      models: {
        currentModelId: 'gemini-4-neon-high',
        availableModels: [
          { modelId: 'gemini-4-neon-low', name: 'Gemini 4 Neon (Low)' },
          { modelId: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' },
          { modelId: 'gemini-pro-orchestrator', name: 'Orchestrator (Carbon)' }
        ]
      },
      configOptions: optionsFor('gemini-4-neon')
    }});
  } else if (msg.method === 'session/set_config_option') {
    const model = msg.params.configId === 'model' ? msg.params.value : 'gemini-4-neon';
    send({ jsonrpc: '2.0', id: msg.id, result: { configOptions: optionsFor(model) } });
  } else if (msg.id !== undefined) {
    send({ jsonrpc: '2.0', id: msg.id, result: {} });
  }
});
"#;
        let mut profile = ProviderProfile {
            keep_loaded: false,
            id: "acp-agy-test".into(),
            kind: "acp:antigravity".into(),
            display_name: "Antigravity".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "command": node.to_string_lossy().to_string(),
                "args": ["-e", script],
                "model": "gemini-4-neon-high",
                "models": [
                    { "name": "gemini-4-neon-high", "source": "remote", "availability": "available", "reasoningEffort": "zero" },
                    { "name": "gemini-4-neon-low", "source": "remote", "availability": "available", "reasoningEffort": "zero" }
                ]
            }),
            config_fields: vec![],
            actions: vec![],
        };
        let runtime = AcpRuntime::default();
        let probe = runtime.probe_profile(&profile).await.unwrap();
        assert_eq!(probe.models.len(), 2);
        assert_eq!(
            probe
                .snapshot
                .model_reasoning
                .get("gemini-4-neon")
                .map(|m| m.options.len()),
            Some(4)
        );
        assert_eq!(
            probe
                .snapshot
                .model_reasoning
                .get("gemini-pro-orchestrator")
                .map(|m| m.options.len()),
            Some(0)
        );

        crate::providers::acp::apply_probe_to_profile(&mut profile, &probe).unwrap();
        assert_eq!(profile.config["model"], "gemini-4-neon");
        let models = crate::providers::llm_models_from_config(&profile.config);
        let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["gemini-4-neon", "gemini-pro-orchestrator"]);
        assert_eq!(models[0].reasoning_effort, "high");
        assert_eq!(models[1].reasoning_effort, "");
        assert!(crate::providers::acp::acp_model_supports_reasoning(
            &profile,
            "gemini-4-neon"
        ));
        assert!(!crate::providers::acp::acp_model_supports_reasoning(
            &profile,
            "gemini-pro-orchestrator"
        ));
        runtime.shutdown_all();
    }

    #[test]
    fn auto_permission_blocks_empty_unknown_traversal_and_destructive_variants() {
        let req = |kind: &str, title: &str, detail: &str| ParsedPermissionRequest {
            session_id: "s1".into(),
            tool_kind: kind.into(),
            title: title.into(),
            detail: detail.into(),
            options: vec![],
        };
        // 正常非破坏性操作仍自动放行
        assert!(should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit file", r"C:\Users\example\project\notes.md"),
            true
        ));
        assert!(should_auto_allow(
            AcpPermissionMode::Auto,
            &req("execute", "Run cargo test", "cargo test --lib"),
            true
        ));
        // 空 detail 或未知 tool_kind 必须交由用户审批
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit file", ""),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("execute", "Run command", ""),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("custom_priv", "Do something", "anything"),
            true
        ));
        // `..` 归约绕过、`\\?\` 前缀与无尾斜杠 `/etc` 均被拦截
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit", r"C:\Users\example\..\..\Windows\System32\drivers\etc\hosts"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("edit", "Edit", r"\\?\C:\Windows\win.ini"),
            true
        ));
        assert!(!should_auto_allow(
            AcpPermissionMode::Auto,
            &req("move", "Move", "/etc"),
            true
        ));
        // 补齐的破坏性命令变体均被拦截
        for cmd in [
            "del notes.txt",
            "rm -Recurse ./build",
            "ri ./temp",
            "/bin/rm foo.txt",
            "find . -name '*.tmp' -delete",
            "ls | xargs rm",
        ] {
            assert!(
                !should_auto_allow(
                    AcpPermissionMode::Auto,
                    &req("execute", "Run command", cmd),
                    true
                ),
                "应拦截高危命令：{cmd}"
            );
        }
    }
}
