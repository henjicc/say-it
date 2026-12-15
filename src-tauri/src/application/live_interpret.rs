//! 实时同声传译（语音输入 → 克隆原音色翻译语音输出 + 可选双语字幕联动）。
//!
//! 职责单一：独占音频采集租约 → 通过沙箱 `JsProviderRuntime` 驱动已安装的
//! `speech-translation` 插件 → 将插件返回的 PCM 译音路由至指定播放设备（如虚拟声卡）、
//! 可选本地监听耳机以及 OBS 独立译音浏览器源，并按需把原文与译文同步推入字幕管线。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

use crate::application::audio_session::{AudioLease, AudioOwner};
use crate::cancellation::CancellationFlag;
use crate::desktop::audio_player::StreamingAudioPlayer;
use crate::desktop::{
    attach_backend_mic_raw_inner, attach_backend_system_audio_raw_inner,
    pause_backend_mic_inner, pause_backend_system_audio_inner, release_backend_mic_inner,
    release_backend_system_audio_inner, start_backend_mic_inner, start_backend_system_audio_inner,
};
use crate::obs_overlay::publish_interpret_audio_pcm16;
use crate::prelude::*;
use crate::providers::plugin::PluginRuntimeSpec;
use crate::providers::plugin_runtime::{self, JsProviderRuntime};
use crate::providers::registry::ModelInfo;
use crate::providers::ProviderProfile;
use crate::state::{RawAudioReceiver, RuntimeState};
use crate::{AsrPreroll, AsrStreamInput};

pub(crate) const LIVE_INTERPRET_STATE_EVENT: &str = "live-interpret-state";
const RUNTIME_INIT_TIMEOUT: Duration = Duration::from_secs(30);
const FINISH_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_HISTORY_ENTRIES: usize = 30;
const DEFAULT_OUTPUT_SAMPLE_RATE: u32 = 24_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LiveInterpretPhase {
    #[default]
    Idle,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LiveInterpretPrefs {
    pub(crate) model: String,
    /// `"mic:default"` / `"mic:<device>"` / `"system:default"`
    pub(crate) source: String,
    pub(crate) target_language: String,
    /// `"once"`（单人实时复刻）| `"always"`（多人动态复刻）| `"preset"`（预设音色）
    pub(crate) voice_mode: String,
    pub(crate) preset_voice: String,
    /// `"obsAudio"` | `"device"` | `"both"`
    pub(crate) audio_output_mode: String,
    /// `"default"` 或具体播放设备名称（如 `CABLE Input` / `BlackHole 2ch`）
    pub(crate) output_device: String,
    /// 是否同时推送一份到监听耳机（默认关闭，防止外放引起回声）
    pub(crate) monitor_enabled: bool,
    pub(crate) monitor_device: String,
    /// 是否同步将原文与译文推送到当前字幕输出（桌面悬浮窗 / OBS 字幕源 / Windows Spout2）
    pub(crate) subtitle_sync_enabled: bool,
}

impl Default for LiveInterpretPrefs {
    fn default() -> Self {
        Self {
            model: String::new(),
            source: "mic:default".into(),
            target_language: "en".into(),
            voice_mode: "once".into(),
            preset_voice: "Tina".into(),
            audio_output_mode: "obsAudio".into(),
            output_device: "default".into(),
            monitor_enabled: false,
            monitor_device: "default".into(),
            subtitle_sync_enabled: true,
        }
    }
}

impl LiveInterpretPrefs {
    fn source_kind_and_device(&self) -> (bool, Option<String>) {
        let (kind, device) = self.source.split_once(':').unwrap_or(("mic", "default"));
        let device =
            (device != "default" && !device.trim().is_empty()).then(|| device.to_string());
        (kind == "system", device)
    }

    fn normalized_voice_mode(&self) -> &'static str {
        match self.voice_mode.trim() {
            "always" => "always",
            "preset" => "preset",
            _ => "once",
        }
    }

    fn normalized_audio_output_mode(&self) -> &'static str {
        match self.audio_output_mode.trim() {
            "device" => "device",
            "both" => "both",
            _ => "obsAudio",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretEntry {
    pub(crate) id: u64,
    pub(crate) original: String,
    pub(crate) translation: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretStateSnapshot {
    pub(crate) phase: LiveInterpretPhase,
    pub(crate) original_text: String,
    pub(crate) translation_text: String,
    pub(crate) history: Vec<LiveInterpretEntry>,
    pub(crate) error: Option<String>,
    pub(crate) model: String,
    pub(crate) target_language: String,
    pub(crate) voice_mode: String,
    pub(crate) audio_output_mode: String,
    pub(crate) obs_audio_connected: bool,
    pub(crate) subtitle_sync_enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretModelInfo {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) provider_id: String,
    pub(crate) credential_provider_id: Option<String>,
    pub(crate) has_credentials: bool,
}

struct LiveInterpretSession {
    generation: u64,
    phase: LiveInterpretPhase,
    prefs: LiveInterpretPrefs,
    original_text: String,
    translation_text: String,
    history: Vec<LiveInterpretEntry>,
    next_entry_id: u64,
    error: Option<String>,
    stop_flag: Option<Arc<AtomicBool>>,
    done_notify: Option<Arc<Notify>>,
}

impl Default for LiveInterpretSession {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: LiveInterpretPhase::Idle,
            prefs: LiveInterpretPrefs::default(),
            original_text: String::new(),
            translation_text: String::new(),
            history: Vec::new(),
            next_entry_id: 1,
            error: None,
            stop_flag: None,
            done_notify: None,
        }
    }
}

fn profile_has_api_key(state: &RuntimeState, profile: &ProviderProfile) -> bool {
    crate::providers::credential_store::key_for_profile(profile, "apiKey")
        .ok()
        .and_then(|key| state.credentials.get(&key).ok().flatten())
        .is_some_and(|value| !value.trim().is_empty())
}

/// 供纯本地模式切换等外部路径触发优雅停止。
pub(crate) fn request_stop_if_running(app: AppHandle) {
    let state = app.state::<RuntimeState>();
    let stop_to_trigger = {
        let Ok(mut session) = state.live_interpret_runtime.session.lock() else {
            return;
        };
        if matches!(
            session.phase,
            LiveInterpretPhase::Idle | LiveInterpretPhase::Failed
        ) {
            return;
        }
        session.phase = LiveInterpretPhase::Stopping;
        session.stop_flag.clone()
    };
    emit_state(&app);
    if let Some(flag) = stop_to_trigger {
        flag.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct LiveInterpretRuntime {
    session: Mutex<LiveInterpretSession>,
    generation: AtomicU64,
}

fn read_prefs_from_state(state: &RuntimeState, override_prefs: Option<LiveInterpretPrefs>) -> LiveInterpretPrefs {
    if let Some(prefs) = override_prefs {
        return prefs;
    }
    state
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| serde_json::from_value::<LiveInterpretPrefs>(settings.live_interpret_prefs.clone()).ok())
        .unwrap_or_default()
}

fn build_snapshot(state: &RuntimeState) -> LiveInterpretStateSnapshot {
    let obs_audio_connected = state.obs_overlay_runtime.interpret_audio_tx.receiver_count() > 0;
    let Ok(session) = state.live_interpret_runtime.session.lock() else {
        return LiveInterpretStateSnapshot::default();
    };
    LiveInterpretStateSnapshot {
        phase: session.phase,
        original_text: session.original_text.clone(),
        translation_text: session.translation_text.clone(),
        history: session.history.clone(),
        error: session.error.clone(),
        model: session.prefs.model.clone(),
        target_language: session.prefs.target_language.clone(),
        voice_mode: session.prefs.voice_mode.clone(),
        audio_output_mode: session.prefs.audio_output_mode.clone(),
        obs_audio_connected,
        subtitle_sync_enabled: session.prefs.subtitle_sync_enabled,
    }
}

fn emit_state(app: &AppHandle) {
    let state = app.state::<RuntimeState>();
    let snapshot = build_snapshot(&state);
    let _ = app.emit(LIVE_INTERPRET_STATE_EVENT, &snapshot);
}

#[tauri::command]
pub(crate) fn get_live_interpret_state(
    state: State<'_, RuntimeState>,
) -> LiveInterpretStateSnapshot {
    build_snapshot(&state)
}

#[tauri::command]
pub(crate) fn list_live_interpret_models(
    state: State<'_, RuntimeState>,
) -> Result<Vec<LiveInterpretModelInfo>, String> {
    let settings = state
        .providers
        .lock()
        .map_err(|_| "供应商配置锁失败".to_string())?
        .clone();
    let registry = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .clone();
    let models = registry.live_interpret_models(&settings);
    Ok(models
        .into_iter()
        .map(|model| {
            let credential_provider_id = registry
                .credential_provider_id_for_provider(&model.provider_id)
                .map(str::to_string);
            let effective_provider_id = credential_provider_id
                .as_deref()
                .unwrap_or(model.provider_id.as_str());
            let has_credentials = crate::providers::find_profile(&settings, effective_provider_id)
                .map(|profile| profile_has_api_key(&state, profile))
                .unwrap_or(false);
            LiveInterpretModelInfo {
                id: model.id,
                label: model.label,
                provider_id: model.provider_id,
                credential_provider_id,
                has_credentials,
            }
        })
        .collect())
}

fn resolve_live_interpret_plugin(
    state: &RuntimeState,
    requested_model: &str,
) -> Result<(ModelInfo, PluginRuntimeSpec, ProviderProfile), String> {
    let settings = state
        .providers
        .lock()
        .map_err(|_| "供应商配置锁失败".to_string())?
        .clone();
    let registry = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .clone();
    let models = registry.live_interpret_models(&settings);
    if models.is_empty() {
        return Err("尚未安装或启用同声传译插件，请先在「模型与服务 → 插件」中安装。".into());
    }
    let model = if requested_model.trim().is_empty() {
        models[0].clone()
    } else {
        models
            .iter()
            .find(|item| item.id == requested_model.trim())
            .cloned()
            .unwrap_or_else(|| models[0].clone())
    };
    let spec = registry
        .runtime_for_provider(&model.provider_id)?
        .ok_or_else(|| format!("同声传译模型「{}」对应的插件运行时不可用。", model.label))?
        .bind_credentials(state.credentials.clone());

    let mut profile = crate::providers::find_profile(&settings, &model.provider_id)
        .cloned()
        .ok_or_else(|| format!("未找到插件供应商配置：{}", model.provider_id))?;

    // 官方扩展插件复用内置供应商密钥与非敏感配置（例如阿里云百炼的 apiKey 与可选 workspaceId）。
    if let Some(shared_id) = spec.credential_provider_id.clone() {
        let builtin = crate::providers::find_profile(&settings, &shared_id)
            .ok_or_else(|| format!("未找到内置供应商「{shared_id}」的配置。"))?;
        if !profile_has_api_key(state, builtin) {
            let display = builtin.display_name.as_str();
            return Err(format!(
                "请先在「模型与服务 → {display}」填写 API Key，同声传译会自动复用该密钥。"
            ));
        }
        if let (Some(target_map), Some(source_map)) =
            (profile.config.as_object_mut(), builtin.config.as_object())
        {
            for (key, value) in source_map {
                if !spec.secret_fields.iter().any(|secret| secret == key) {
                    target_map.insert(key.clone(), value.clone());
                }
            }
        }
    } else if profile.auth_kind == "api-key" && !profile_has_api_key(state, &profile) {
        return Err(format!(
            "请先在「模型与服务 → {}」填写 API Key。",
            profile.display_name
        ));
    }
    // 防御性确保只暴露非敏感字段给插件初始化载荷。
    if let Some(map) = profile.config.as_object_mut() {
        for field in &spec.secret_fields {
            map.remove(field);
        }
    }
    Ok((model, spec, profile))
}

#[tauri::command]
pub(crate) async fn start_live_interpret(
    app: AppHandle,
    prefs: Option<LiveInterpretPrefs>,
) -> Result<LiveInterpretStateSnapshot, String> {
    let state = app.state::<RuntimeState>();
    crate::application::execution_mode::ensure_online_data_allowed(&state, "同声传译")?;
    let mut prefs = read_prefs_from_state(&state, prefs);
    let (model_info, plugin_spec, profile) = resolve_live_interpret_plugin(&state, &prefs.model)?;
    prefs.model = model_info.id.clone();

    // 若旧会话仍在运行或停止中，等待旧 worker 彻底释放采集与播放资源后再启动，避免音频设备冲突。
    let prev_done = {
        let session = state
            .live_interpret_runtime
            .session
            .lock()
            .map_err(|_| "同声传译状态锁失败".to_string())?;
        if matches!(session.phase, LiveInterpretPhase::Idle | LiveInterpretPhase::Failed) {
            None
        } else {
            session.done_notify.clone()
        }
    };
    if let Some(done) = prev_done {
        let notified = done.notified();
        let _ = stop_live_interpret(app.clone()).await;
        if tokio::time::timeout(Duration::from_secs(4), notified)
            .await
            .is_err()
        {
            return Err("上一次同声传译会话仍在收尾中，请稍候再试。".into());
        }
    }

    let lease = state.audio_session.acquire(AudioOwner::LiveInterpret)?;
    let (is_system_audio, input_device) = prefs.source_kind_and_device();
    let generation = state
        .live_interpret_runtime
        .generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let done_notify = Arc::new(Notify::new());

    // 预检本地输出设备存在性；`Option<Option<String>>` 外层表示是否启用，内层 `None` 表示系统默认设备。
    let output_mode = prefs.normalized_audio_output_mode();
    let main_device_target: Option<Option<String>> = if output_mode == "device" || output_mode == "both" {
        match StreamingAudioPlayer::validate_device(Some(&prefs.output_device)) {
            Ok(target) => Some(target),
            Err(error) => {
                let _ = state.audio_session.release(&lease);
                return Err(error);
            }
        }
    } else {
        None
    };

    let monitor_device_target: Option<Option<String>> = if prefs.monitor_enabled {
        match StreamingAudioPlayer::validate_device(Some(&prefs.monitor_device)) {
            Ok(target) => {
                if main_device_target.as_ref() == Some(&target) {
                    None
                } else {
                    Some(target)
                }
            }
            Err(error) => {
                let _ = state.audio_session.release(&lease);
                return Err(format!("本地监听耳机不可用：{error}"));
            }
        }
    } else {
        None
    };

    // 启动麦克风或系统音频采集。
    let audio_setup: Result<(u32, RawAudioReceiver), String> = (|| {
        let start_resp = if is_system_audio {
            start_backend_system_audio_inner(input_device.clone(), &state, &lease)?
        } else {
            start_backend_mic_inner(input_device.clone(), &state, &lease)?
        };
        let (_, rx) = if is_system_audio {
            attach_backend_system_audio_raw_inner(&state)?
        } else {
            attach_backend_mic_raw_inner(&state, AsrPreroll::Disabled)?
        };
        Ok((start_resp.sample_rate, rx))
    })();

    let (input_sample_rate, raw_rx) = match audio_setup {
        Ok(pair) => pair,
        Err(error) => {
            if is_system_audio {
                let _ = release_backend_system_audio_inner(&state, &lease);
            } else {
                let _ = release_backend_mic_inner(&state, &lease);
            }
            let _ = state.audio_session.release(&lease);
            return Err(error);
        }
    };

    let customization = crate::application::customization::resolve_for_model(&state, &model_info.id);
    if prefs.subtitle_sync_enabled {
        crate::application::subtitles::begin_external_bilingual_caption(&app);
    }

    {
        let mut session = state
            .live_interpret_runtime
            .session
            .lock()
            .map_err(|_| "同声传译状态锁失败".to_string())?;
        session.generation = generation;
        session.phase = LiveInterpretPhase::Starting;
        session.prefs = prefs.clone();
        session.original_text.clear();
        session.translation_text.clear();
        session.error = None;
        session.stop_flag = Some(stop_flag.clone());
        session.done_notify = Some(done_notify.clone());
    }
    emit_state(&app);

    let app_clone = app.clone();
    let worker_prefs = prefs.clone();
    let worker_lease = lease.clone();
    let worker_done = done_notify.clone();
    let subtitle_sync_active = prefs.subtitle_sync_enabled;
    let spawn_result = plugin_runtime::spawn_js_worker("live-interpret", move || {
        run_live_interpret_worker(
            app_clone,
            generation,
            worker_prefs,
            model_info,
            plugin_spec,
            profile,
            customization,
            input_sample_rate,
            raw_rx,
            stop_flag,
            worker_done,
            worker_lease,
            is_system_audio,
            subtitle_sync_active,
            main_device_target,
            monitor_device_target,
        );
    });

    if let Err(error) = spawn_result {
        cleanup_worker_resources(
            &app,
            generation,
            Some(error.clone()),
            lease,
            is_system_audio,
            subtitle_sync_active,
            done_notify,
        );
        return Err(error);
    }

    Ok(build_snapshot(&state))
}

#[tauri::command]
pub(crate) async fn stop_live_interpret(
    app: AppHandle,
) -> Result<LiveInterpretStateSnapshot, String> {
    let state = app.state::<RuntimeState>();
    let stop_to_trigger = {
        let mut session = state
            .live_interpret_runtime
            .session
            .lock()
            .map_err(|_| "同声传译状态锁失败".to_string())?;
        if matches!(
            session.phase,
            LiveInterpretPhase::Idle | LiveInterpretPhase::Failed
        ) {
            return Ok(build_snapshot(&state));
        }
        session.phase = LiveInterpretPhase::Stopping;
        session.stop_flag.clone()
    };
    emit_state(&app);
    if let Some(flag) = stop_to_trigger {
        flag.store(true, Ordering::Release);
    }
    Ok(build_snapshot(&state))
}

#[tauri::command]
pub(crate) async fn toggle_live_interpret(
    app: AppHandle,
    prefs: Option<LiveInterpretPrefs>,
) -> Result<LiveInterpretStateSnapshot, String> {
    let running = {
        let state = app.state::<RuntimeState>();
        state
            .live_interpret_runtime
            .session
            .lock()
            .map(|s| !matches!(s.phase, LiveInterpretPhase::Idle | LiveInterpretPhase::Failed))
            .unwrap_or(false)
    };
    if running {
        stop_live_interpret(app).await
    } else {
        start_live_interpret(app, prefs).await
    }
}

#[allow(clippy::too_many_arguments)]
fn run_live_interpret_worker(
    app: AppHandle,
    generation: u64,
    prefs: LiveInterpretPrefs,
    model_info: ModelInfo,
    plugin_spec: PluginRuntimeSpec,
    profile: ProviderProfile,
    customization: crate::providers::RequestCustomization,
    input_sample_rate: u32,
    mut raw_rx: RawAudioReceiver,
    stop_flag: Arc<AtomicBool>,
    done_notify: Arc<Notify>,
    lease: AudioLease,
    is_system_audio: bool,
    subtitle_sync_active: bool,
    main_device_target: Option<Option<String>>,
    monitor_device_target: Option<Option<String>>,
) {
    let main_player = match main_device_target.as_ref() {
        Some(target) => match StreamingAudioPlayer::open(target.as_deref()) {
            Ok(player) => Some(player),
            Err(error) => {
                cleanup_worker_resources(
                    &app,
                    generation,
                    Some(error),
                    lease,
                    is_system_audio,
                    subtitle_sync_active,
                    done_notify,
                );
                return;
            }
        },
        None => None,
    };
    let monitor_player = match monitor_device_target.as_ref() {
        Some(target) => match StreamingAudioPlayer::open(target.as_deref()) {
            Ok(player) => Some(player),
            Err(error) => {
                drop(main_player);
                cleanup_worker_resources(
                    &app,
                    generation,
                    Some(format!("打开本地监听耳机失败：{error}")),
                    lease,
                    is_system_audio,
                    subtitle_sync_active,
                    done_notify,
                );
                return;
            }
        },
        None => None,
    };
    // 独立的 QuickJS 取消位：用户点击停止时先置 `stop_flag` 跳出采集循环，保持 runtime 可执行优雅收尾。
    let js_cancel = Arc::new(CancellationFlag::new(false));
    let runtime = match JsProviderRuntime::create(
        plugin_spec,
        &profile,
        RUNTIME_INIT_TIMEOUT,
        js_cancel.clone(),
        HashMap::new(),
    ) {
        Ok(rt) => rt,
        Err(error) => {
            drop(main_player);
            drop(monitor_player);
            cleanup_worker_resources(
                &app,
                generation,
                Some(error),
                lease,
                is_system_audio,
                subtitle_sync_active,
                done_notify,
            );
            return;
        }
    };

    let mut start_payload = serde_json::Map::new();
    start_payload.insert("providerId".into(), json!(profile.id));
    start_payload.insert("model".into(), json!(model_info.id));
    start_payload.insert("sampleRate".into(), json!(OUTPUT_RATE));
    start_payload.insert("targetLanguage".into(), json!(prefs.target_language));
    start_payload.insert("voiceMode".into(), json!(prefs.normalized_voice_mode()));
    start_payload.insert("presetVoice".into(), json!(prefs.preset_voice));
    start_payload.insert("config".into(), profile.config.clone());
    customization.write_into(&mut start_payload);

    if let Err(error) = runtime.call(
        "realtimeStart",
        &Value::Object(start_payload),
        RUNTIME_INIT_TIMEOUT,
    ) {
        drop(runtime);
        drop(main_player);
        drop(monitor_player);
        cleanup_worker_resources(
            &app,
            generation,
            Some(error),
            lease,
            is_system_audio,
            subtitle_sync_active,
            done_notify,
        );
        return;
    }

    let mut dsp = StreamDsp::new(DspParams::default(), input_sample_rate);
    let output_mode = prefs.normalized_audio_output_mode();
    let send_to_obs_audio = output_mode == "obsAudio" || output_mode == "both";

    crate::application::diagnostics::event(
        "info",
        "liveInterpret.sessionStarted",
        json!({
            "model": model_info.id,
            "targetLanguage": prefs.target_language,
            "voiceMode": prefs.normalized_voice_mode(),
            "audioOutputMode": output_mode,
            "inputSampleRate": input_sample_rate,
            "mainDevice": main_player.as_ref().map(|p| json!({
                "name": p.device_name(),
                "rate": p.output_sample_rate(),
                "channels": p.channels(),
                "format": p.sample_format_label(),
            })),
            "monitorDevice": monitor_player.as_ref().map(|p| p.device_name()),
            "sendToObsAudio": send_to_obs_audio,
        }),
    );

    let mut session_error: Option<String> = None;
    let mut ready = false;
    let mut finished = false;
    let mut pcm_pending: Vec<u8> = Vec::with_capacity(6400);
    let mut last_send = Instant::now();
    let mut audio_chunks: u64 = 0;
    let mut audio_bytes: u64 = 0;
    let mut last_event_counts: Value = Value::Null;
    // 每约 100ms 发送一帧 16kHz 16-bit PCM（3200 字节），保持低延迟与稳定分包。
    const FRAME_BYTES: usize = 3200;

    let process_events = |events: Vec<Value>,
                              ready: &mut bool,
                              finished: &mut bool,
                              session_error: &mut Option<String>,
                              audio_chunks: &mut u64,
                              audio_bytes: &mut u64,
                              last_event_counts: &mut Value| {
        let state = app.state::<RuntimeState>();
        let mut ui_dirty = false;
        let mut latest_caption: Option<(String, String)> = None;

        for event in events {
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "ready" => {
                    *ready = true;
                    crate::application::diagnostics::event(
                        "info",
                        "liveInterpret.sessionReady",
                        json!({
                            "sessionInfo": event.get("sessionInfo").cloned().unwrap_or(Value::Null),
                        }),
                    );
                    if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                        if session.generation == generation
                            && session.phase == LiveInterpretPhase::Starting
                        {
                            session.phase = LiveInterpretPhase::Running;
                            ui_dirty = true;
                        }
                    }
                }
                "sourceDelta" => {
                    let delta = event.get("text").and_then(Value::as_str).unwrap_or("");
                    if !delta.is_empty() {
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.original_text.push_str(delta);
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "sourceFinal" => {
                    let text = event.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    if !text.is_empty() {
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.original_text = text.to_string();
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "translationDelta" => {
                    let delta = event.get("text").and_then(Value::as_str).unwrap_or("");
                    if !delta.is_empty() {
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.translation_text.push_str(delta);
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "translationFinal" => {
                    let text = event.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                        if session.generation == generation {
                            let final_translation = if !text.is_empty() {
                                text.to_string()
                            } else {
                                session.translation_text.trim().to_string()
                            };
                            let final_original = session.original_text.trim().to_string();
                            if !final_translation.is_empty() || !final_original.is_empty() {
                                let entry_id = session.next_entry_id;
                                session.next_entry_id += 1;
                                session.history.push(LiveInterpretEntry {
                                    id: entry_id,
                                    original: final_original.clone(),
                                    translation: final_translation.clone(),
                                });
                                if session.history.len() > MAX_HISTORY_ENTRIES {
                                    let drop_count = session.history.len() - MAX_HISTORY_ENTRIES;
                                    session.history.drain(..drop_count);
                                }
                                latest_caption = Some((final_original, final_translation));
                            }
                            session.original_text.clear();
                            session.translation_text.clear();
                            ui_dirty = true;
                        }
                    }
                }
                "audio" => {
                    if let Some(b64) = event.get("dataBase64").and_then(Value::as_str) {
                        if let Ok(pcm) = STANDARD.decode(b64) {
                            let rate = event
                                .get("sampleRate")
                                .and_then(Value::as_u64)
                                .map(|r| r as u32)
                                .unwrap_or(DEFAULT_OUTPUT_SAMPLE_RATE);
                            *audio_chunks += 1;
                            *audio_bytes += pcm.len() as u64;
                            if *audio_chunks == 1 {
                                let peak = pcm
                                    .chunks_exact(2)
                                    .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
                                    .max()
                                    .unwrap_or(0);
                                crate::application::diagnostics::event(
                                    "info",
                                    "liveInterpret.firstAudioChunk",
                                    json!({
                                        "sampleRate": rate,
                                        "pcmBytes": pcm.len(),
                                        "peakI16": peak,
                                        "hasMainPlayer": main_player.is_some(),
                                        "sendToObsAudio": send_to_obs_audio,
                                    }),
                                );
                            }
                            if let Some(player) = main_player.as_ref() {
                                player.push_pcm16_mono(&pcm, rate);
                            }
                            if let Some(monitor) = monitor_player.as_ref() {
                                monitor.push_pcm16_mono(&pcm, rate);
                            }
                            if send_to_obs_audio {
                                publish_interpret_audio_pcm16(&state, rate, &pcm);
                            }
                        }
                    }
                }
                "diagnostics" => {
                    if let Some(counts) = event.get("eventCounts") {
                        *last_event_counts = counts.clone();
                    }
                }
                "finished" => {
                    *finished = true;
                }
                "error" => {
                    let message = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("同声传译服务异常");
                    *session_error = Some(message.to_string());
                    *finished = true;
                }
                _ => {}
            }
        }

        if prefs.subtitle_sync_enabled {
            if let Some((original, translation)) = latest_caption {
                crate::application::subtitles::push_external_bilingual_caption(
                    &app,
                    &original,
                    &translation,
                );
            }
        }
        if ui_dirty {
            emit_state(&app);
        }
    };

    process_events(
        runtime.take_events(),
        &mut ready,
        &mut finished,
        &mut session_error,
        &mut audio_chunks,
        &mut audio_bytes,
        &mut last_event_counts,
    );

    // 握手期间最多缓存 2 秒 16kHz 16-bit PCM（64000 字节），防止慢握手后一次性冲刷超大积压音频。
    const MAX_PRE_READY_BYTES: usize = 64_000;
    let mut last_keepalive = Instant::now();

    while !stop_flag.load(Ordering::Acquire) && !finished {
        // 持续推进运行时 deadline，避免长静默或慢握手期间 WebSocket 后台任务因过期被误断。
        if last_keepalive.elapsed() >= Duration::from_secs(1) {
            let _ = runtime.refresh_deadline(Duration::from_secs(15));
            last_keepalive = Instant::now();
        }
        if let Err(error) = runtime.dispatch_host_events() {
            session_error = Some(error);
            break;
        }
        process_events(
            runtime.take_events(),
            &mut ready,
            &mut finished,
            &mut session_error,
            &mut audio_chunks,
            &mut audio_bytes,
            &mut last_event_counts,
        );
        if finished {
            break;
        }

        // 排空本轮采集到的麦克风音频。
        let mut received_any = false;
        while let Ok(input) = raw_rx.try_recv() {
            received_any = true;
            match input {
                AsrStreamInput::RawF32(samples) => {
                    let pcm = dsp.process(&samples);
                    if !pcm.is_empty() {
                        pcm_pending.extend_from_slice(&pcm);
                        if !ready && pcm_pending.len() > MAX_PRE_READY_BYTES {
                            let excess = pcm_pending.len() - MAX_PRE_READY_BYTES;
                            pcm_pending.drain(..excess);
                        }
                    }
                }
                AsrStreamInput::Failed(message) => {
                    session_error = Some(message);
                    finished = true;
                    break;
                }
                AsrStreamInput::Finish | AsrStreamInput::Stop => {
                    stop_flag.store(true, Ordering::Release);
                    break;
                }
            }
        }

        if ready
            && !pcm_pending.is_empty()
            && (pcm_pending.len() >= FRAME_BYTES || last_send.elapsed() >= Duration::from_millis(120))
        {
            let chunk = std::mem::take(&mut pcm_pending);
            last_send = Instant::now();
            if let Err(error) = runtime.call_audio(chunk) {
                session_error = Some(error);
                break;
            }
        }

        if !received_any {
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    // 优雅收尾：此时 QuickJS 取消位仍未置位，可正常刷完尾部音频并等待上游回传终态。
    if session_error.is_none() && !finished && ready {
        if !pcm_pending.is_empty() {
            let _ = runtime.call_audio(std::mem::take(&mut pcm_pending));
        }
        let _ = runtime.call("realtimeFinish", &json!({}), FINISH_TIMEOUT);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !finished && Instant::now() < deadline {
            if runtime.dispatch_host_events().is_err() {
                break;
            }
            process_events(
                runtime.take_events(),
                &mut ready,
                &mut finished,
                &mut session_error,
                &mut audio_chunks,
                &mut audio_bytes,
                &mut last_event_counts,
            );
            if finished {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = runtime.call("realtimeStop", &json!({}), Duration::from_secs(2));
    for event in runtime.take_events() {
        if event.get("type").and_then(Value::as_str) == Some("diagnostics") {
            if let Some(counts) = event.get("eventCounts") {
                last_event_counts = counts.clone();
            }
        }
    }
    js_cancel.store(true, Ordering::Release);
    drop(runtime);

    crate::application::diagnostics::event(
        "info",
        "liveInterpret.sessionEnded",
        json!({
            "audioChunks": audio_chunks,
            "audioBytes": audio_bytes,
            "serverEvents": last_event_counts,
            "hasError": session_error.is_some(),
        }),
    );

    if let Some(player) = main_player.as_ref() {
        player.clear();
    }
    if let Some(monitor) = monitor_player.as_ref() {
        monitor.clear();
    }
    drop(main_player);
    drop(monitor_player);

    cleanup_worker_resources(
        &app,
        generation,
        session_error,
        lease,
        is_system_audio,
        subtitle_sync_active,
        done_notify,
    );
}

fn cleanup_worker_resources(
    app: &AppHandle,
    generation: u64,
    error: Option<String>,
    lease: AudioLease,
    is_system_audio: bool,
    subtitle_sync_active: bool,
    done_notify: Arc<Notify>,
) {
    let state = app.state::<RuntimeState>();

    // worker 始终释放自己持有的音频采集与租约，不受 generation 变更影响。
    if is_system_audio {
        let _ = pause_backend_system_audio_inner(&state, &lease);
        let _ = release_backend_system_audio_inner(&state, &lease);
    } else {
        let _ = pause_backend_mic_inner(&state, &lease);
        let _ = release_backend_mic_inner(&state, &lease);
    }
    let _ = state.audio_session.release(&lease);
    if subtitle_sync_active {
        crate::application::subtitles::end_external_bilingual_caption(app);
    }

    if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
        if session.generation == generation {
            session.stop_flag = None;
            session.done_notify = None;
            session.phase = if error.is_some() {
                LiveInterpretPhase::Failed
            } else {
                LiveInterpretPhase::Idle
            };
            session.error = error;
        }
    }
    done_notify.notify_waiters();
    emit_state(app);
}
