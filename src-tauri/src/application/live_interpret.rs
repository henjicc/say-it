//! 实时同声传译（语音输入 → 克隆原音色翻译语音输出 + 可选双语字幕联动）。
//!
//! 职责单一：独占音频采集租约 → 通过沙箱 `JsProviderRuntime` 驱动已安装的
//! `speech-translation` 插件 → 将插件返回的 PCM 译音路由至指定播放设备（如虚拟声卡）、
//! 可选本地监听耳机以及 OBS 独立译音浏览器源，并按需把原文与译文同步推入字幕管线。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

use crate::application::audio_session::{AudioLease, AudioOwner};
use crate::application::subtitle_document::{to_srt, SubtitleCue};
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
const MAX_HISTORY_ENTRIES: usize = 60;
const MAX_RECORDED_TURNS: usize = 5_000;
const DEFAULT_OUTPUT_SAMPLE_RATE: u32 = 24_000;
const COMPACT_TURN_GAP_MS: u64 = 250;
const TRAILING_AUDIO_WINDOW: Duration = Duration::from_millis(600);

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
    /// `"none"`（仅文字与字幕）| `"obsAudio"` | `"device"` | `"both"`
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
            "none" => "none",
            "device" => "device",
            "both" => "both",
            _ => "obsAudio",
        }
    }

    fn audio_output_enabled(&self) -> bool {
        self.normalized_audio_output_mode() != "none"
    }
}

fn build_realtime_start_payload(
    profile: &ProviderProfile,
    model_id: &str,
    prefs: &LiveInterpretPrefs,
    customization: &crate::providers::RequestCustomization,
) -> Value {
    let mut start_payload = serde_json::Map::new();
    start_payload.insert("providerId".into(), json!(profile.id));
    start_payload.insert("model".into(), json!(model_id));
    start_payload.insert("sampleRate".into(), json!(OUTPUT_RATE));
    start_payload.insert("targetLanguage".into(), json!(prefs.target_language));
    start_payload.insert("outputAudio".into(), json!(prefs.audio_output_enabled()));
    start_payload.insert("voiceMode".into(), json!(prefs.normalized_voice_mode()));
    start_payload.insert("presetVoice".into(), json!(prefs.preset_voice));
    start_payload.insert("config".into(), profile.config.clone());
    customization.write_into(&mut start_payload);
    Value::Object(start_payload)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretEntry {
    pub(crate) id: u64,
    pub(crate) original: String,
    pub(crate) translation: String,
}

#[derive(Clone, Debug)]
struct RecordedTurn {
    id: u64,
    original: String,
    translation: String,
    /// 相对本次会话就绪时刻的墙钟起止毫秒，用于「全程录制时间轴」对齐外部录屏/会议录音。
    wall_begin_ms: u64,
    wall_end_ms: u64,
    /// 在本次会话临时 PCM 文件中的字节偏移与长度（16-bit LE 单声道）。
    pcm_offset_bytes: u64,
    pcm_len_bytes: u64,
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
    pub(crate) recorded_turn_count: usize,
    pub(crate) has_audio: bool,
    pub(crate) recorded_audio_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LiveInterpretExportKind {
    Bundle,
    Srt,
    Audio,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LiveInterpretTimelineMode {
    Compact,
    Realtime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LiveInterpretTextMode {
    Bilingual,
    TranslationOnly,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretExportRequest {
    pub(crate) kind: LiveInterpretExportKind,
    pub(crate) timeline_mode: LiveInterpretTimelineMode,
    pub(crate) text_mode: LiveInterpretTextMode,
    pub(crate) target_path: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveInterpretExportResult {
    pub(crate) files: Vec<String>,
    pub(crate) turn_count: usize,
    pub(crate) duration_ms: u64,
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
    recorded_turns: Vec<RecordedTurn>,
    recording_pcm_path: Option<PathBuf>,
    recording_sample_rate: u32,
    recorded_audio_ms: u64,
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
            recorded_turns: Vec::new(),
            recording_pcm_path: None,
            recording_sample_rate: DEFAULT_OUTPUT_SAMPLE_RATE,
            recorded_audio_ms: 0,
            next_entry_id: 1,
            error: None,
            stop_flag: None,
            done_notify: None,
        }
    }
}

fn remove_temp_pcm(path: &mut Option<PathBuf>) {
    if let Some(old_path) = path.take() {
        let _ = fs::remove_file(old_path);
    }
}

fn create_recording_pcm_path(generation: u64) -> PathBuf {
    std::env::temp_dir().join(format!(
        "sayit-live-interpret-{}-{generation}.pcm",
        std::process::id()
    ))
}

fn pcm_bytes_to_ms(bytes: u64, sample_rate: u32) -> u64 {
    if sample_rate == 0 {
        return 0;
    }
    let samples = bytes / 2;
    samples.saturating_mul(1000) / (sample_rate as u64)
}

fn ms_to_pcm_bytes(ms: u64, sample_rate: u32) -> u64 {
    let samples = ms.saturating_mul(sample_rate as u64) / 1000;
    samples.saturating_mul(2)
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

impl Drop for LiveInterpretRuntime {
    fn drop(&mut self) {
        if let Ok(mut session) = self.session.lock() {
            remove_temp_pcm(&mut session.recording_pcm_path);
        }
    }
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
        recorded_turn_count: session.recorded_turns.len(),
        has_audio: session.recording_pcm_path.is_some() && session.recorded_audio_ms > 0,
        recorded_audio_ms: session.recorded_audio_ms,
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
    let audio_output_enabled = prefs.audio_output_enabled();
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

    let monitor_device_target: Option<Option<String>> = if audio_output_enabled && prefs.monitor_enabled {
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
        session.history.clear();
        session.recorded_turns.clear();
        session.recorded_audio_ms = 0;
        session.recording_sample_rate = DEFAULT_OUTPUT_SAMPLE_RATE;
        remove_temp_pcm(&mut session.recording_pcm_path);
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

    let start_payload = build_realtime_start_payload(&profile, &model_info.id, &prefs, &customization);

    if let Err(error) = runtime.call(
        "realtimeStart",
        &start_payload,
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
    let audio_output_enabled = prefs.audio_output_enabled();
    let send_to_obs_audio = output_mode == "obsAudio" || output_mode == "both";

    crate::application::diagnostics::event(
        "info",
        "liveInterpret.sessionStarted",
        json!({
            "model": model_info.id,
            "targetLanguage": prefs.target_language,
            "voiceMode": prefs.normalized_voice_mode(),
            "audioOutputMode": output_mode,
            "outputAudio": audio_output_enabled,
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
    let mut session_started_at = Instant::now();
    let mut pcm_writer: Option<BufWriter<File>> = None;
    let mut pcm_written_bytes: u64 = 0;
    let mut recording_sample_rate: u32 = DEFAULT_OUTPUT_SAMPLE_RATE;
    let mut active_wall_begin_ms: Option<u64> = None;
    let mut active_pcm_offset_bytes: u64 = 0;
    let mut active_pcm_len_bytes: u64 = 0;
    let mut last_turn_accepting_audio = false;
    let mut last_turn_finalized_at: Option<Instant> = None;
    // 每约 100ms 发送一帧 16kHz 16-bit PCM（3200 字节），保持低延迟与稳定分包。
    const FRAME_BYTES: usize = 3200;

    let process_events = |events: Vec<Value>,
                          ready: &mut bool,
                          finished: &mut bool,
                          session_error: &mut Option<String>,
                          audio_chunks: &mut u64,
                          audio_bytes: &mut u64,
                          last_event_counts: &mut Value,
                          session_started_at: &mut Instant,
                          pcm_writer: &mut Option<BufWriter<File>>,
                          pcm_written_bytes: &mut u64,
                          recording_sample_rate: &mut u32,
                          active_wall_begin_ms: &mut Option<u64>,
                          active_pcm_offset_bytes: &mut u64,
                          active_pcm_len_bytes: &mut u64,
                          last_turn_accepting_audio: &mut bool,
                          last_turn_finalized_at: &mut Option<Instant>| {
        let state = app.state::<RuntimeState>();
        let mut ui_dirty = false;
        let mut latest_caption: Option<(String, String, bool, bool)> = None;

        for event in events {
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            let elapsed_ms = session_started_at.elapsed().as_millis() as u64;
            match kind {
                "ready" => {
                    if !*ready {
                        *session_started_at = Instant::now();
                    }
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
                        if active_wall_begin_ms.is_none() {
                            *active_wall_begin_ms = Some(elapsed_ms);
                        }
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.original_text.push_str(delta);
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                    true,
                                    true,
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "sourceFinal" => {
                    let text = event.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    if !text.is_empty() {
                        if active_wall_begin_ms.is_none() {
                            *active_wall_begin_ms = Some(elapsed_ms);
                        }
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.original_text = text.to_string();
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                    false,
                                    true,
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "translationDelta" => {
                    let delta = event.get("text").and_then(Value::as_str).unwrap_or("");
                    if !delta.is_empty() {
                        if *last_turn_accepting_audio {
                            *last_turn_accepting_audio = false;
                            *last_turn_finalized_at = None;
                            *active_pcm_offset_bytes = *pcm_written_bytes;
                            *active_pcm_len_bytes = 0;
                        }
                        if active_wall_begin_ms.is_none() {
                            *active_wall_begin_ms = Some(elapsed_ms);
                        }
                        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                            if session.generation == generation {
                                session.translation_text.push_str(delta);
                                latest_caption = Some((
                                    session.original_text.clone(),
                                    session.translation_text.clone(),
                                    false,
                                    true,
                                ));
                                ui_dirty = true;
                            }
                        }
                    }
                }
                "translationFinal" => {
                    let text = event.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    if let Some(writer) = pcm_writer.as_mut() {
                        let _ = writer.flush();
                    }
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
                                let audio_dur_ms =
                                    pcm_bytes_to_ms(*active_pcm_len_bytes, *recording_sample_rate);
                                let wall_begin = active_wall_begin_ms
                                    .unwrap_or_else(|| elapsed_ms.saturating_sub(audio_dur_ms.max(800)));
                                if session.recorded_turns.len() < MAX_RECORDED_TURNS {
                                    session.recorded_turns.push(RecordedTurn {
                                        id: entry_id,
                                        original: final_original.clone(),
                                        translation: final_translation.clone(),
                                        wall_begin_ms: wall_begin,
                                        wall_end_ms: elapsed_ms.max(wall_begin),
                                        pcm_offset_bytes: *active_pcm_offset_bytes,
                                        pcm_len_bytes: *active_pcm_len_bytes,
                                    });
                                }
                                latest_caption = Some((final_original, final_translation, false, false));
                                *last_turn_accepting_audio = true;
                                *last_turn_finalized_at = Some(Instant::now());
                            }
                            session.original_text.clear();
                            session.translation_text.clear();
                            *active_wall_begin_ms = None;
                            *active_pcm_offset_bytes = *pcm_written_bytes;
                            *active_pcm_len_bytes = 0;
                            ui_dirty = true;
                        }
                    }
                }
                "audio" => {
                    // 关闭声音输出时即便旧版插件仍回传音频帧也直接丢弃，保证不出声、不推 OBS、不录临时音轨。
                    if !audio_output_enabled {
                        continue;
                    }
                    if let Some(b64) = event.get("dataBase64").and_then(Value::as_str) {
                        if let Ok(pcm) = STANDARD.decode(b64) {
                            if pcm.is_empty() {
                                continue;
                            }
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

                            // 录制译后 16-bit 单声道 PCM 到临时文件，供会话结束后零额外调用导出 WAV + 对齐 SRT。
                            let prev_written = *pcm_written_bytes;
                            if pcm_writer.is_none() {
                                let path = create_recording_pcm_path(generation);
                                if let Ok(file) = File::create(&path) {
                                    *pcm_writer = Some(BufWriter::new(file));
                                    *recording_sample_rate = rate.max(8_000);
                                    if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                                        if session.generation == generation {
                                            session.recording_pcm_path = Some(path);
                                            session.recording_sample_rate = *recording_sample_rate;
                                        }
                                    }
                                }
                            }
                            if let Some(writer) = pcm_writer.as_mut() {
                                if writer.write_all(&pcm).is_ok() {
                                    let chunk_len = pcm.len() as u64;
                                    *pcm_written_bytes += chunk_len;
                                    let attach_to_prev = *last_turn_accepting_audio
                                        && last_turn_finalized_at
                                            .is_some_and(|t| t.elapsed() <= TRAILING_AUDIO_WINDOW);
                                    if !attach_to_prev && *last_turn_accepting_audio {
                                        *last_turn_accepting_audio = false;
                                        *last_turn_finalized_at = None;
                                        *active_pcm_offset_bytes = prev_written;
                                        *active_pcm_len_bytes = 0;
                                    }
                                    if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
                                        if session.generation == generation {
                                            let prev_has_audio = session.recorded_audio_ms > 0;
                                            session.recorded_audio_ms =
                                                pcm_bytes_to_ms(*pcm_written_bytes, *recording_sample_rate);
                                            if !prev_has_audio && session.recorded_audio_ms > 0 {
                                                ui_dirty = true;
                                            }
                                            if attach_to_prev {
                                                if let Some(last) = session.recorded_turns.last_mut() {
                                                    if last.pcm_offset_bytes + last.pcm_len_bytes == prev_written {
                                                        last.pcm_len_bytes += chunk_len;
                                                        last.wall_end_ms = elapsed_ms.max(last.wall_end_ms);
                                                        *active_pcm_offset_bytes = *pcm_written_bytes;
                                                    } else {
                                                        *last_turn_accepting_audio = false;
                                                        *last_turn_finalized_at = None;
                                                        *active_pcm_offset_bytes = prev_written;
                                                        *active_pcm_len_bytes = chunk_len;
                                                    }
                                                }
                                            } else {
                                                if *active_pcm_len_bytes == 0 {
                                                    *active_pcm_offset_bytes = prev_written;
                                                }
                                                *active_pcm_len_bytes += chunk_len;
                                                if active_wall_begin_ms.is_none() {
                                                    *active_wall_begin_ms = Some(elapsed_ms);
                                                }
                                            }
                                        }
                                    }
                                }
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
            if let Some((original, translation, orig_partial, trans_partial)) = latest_caption {
                crate::application::subtitles::push_external_bilingual_caption(
                    &app,
                    &original,
                    &translation,
                    orig_partial,
                    trans_partial,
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
        &mut session_started_at,
        &mut pcm_writer,
        &mut pcm_written_bytes,
        &mut recording_sample_rate,
        &mut active_wall_begin_ms,
        &mut active_pcm_offset_bytes,
        &mut active_pcm_len_bytes,
        &mut last_turn_accepting_audio,
        &mut last_turn_finalized_at,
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
            &mut session_started_at,
            &mut pcm_writer,
            &mut pcm_written_bytes,
            &mut recording_sample_rate,
            &mut active_wall_begin_ms,
            &mut active_pcm_offset_bytes,
            &mut active_pcm_len_bytes,
            &mut last_turn_accepting_audio,
            &mut last_turn_finalized_at,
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
                &mut session_started_at,
                &mut pcm_writer,
                &mut pcm_written_bytes,
                &mut recording_sample_rate,
                &mut active_wall_begin_ms,
                &mut active_pcm_offset_bytes,
                &mut active_pcm_len_bytes,
                &mut last_turn_accepting_audio,
                &mut last_turn_finalized_at,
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

    // 结束前把尚未收到 `translationFinal` 的尾部半句也落入录制列表，避免手动停止丢最后一句。
    if let Some(mut writer) = pcm_writer.take() {
        let _ = writer.flush();
    }
    {
        let state = app.state::<RuntimeState>();
        let elapsed_ms = session_started_at.elapsed().as_millis() as u64;
        if let Ok(mut session) = state.live_interpret_runtime.session.lock() {
            if session.generation == generation {
                let pending_original = session.original_text.trim().to_string();
                let pending_translation = session.translation_text.trim().to_string();
                if !pending_original.is_empty() || !pending_translation.is_empty() {
                    let entry_id = session.next_entry_id;
                    session.next_entry_id += 1;
                    session.history.push(LiveInterpretEntry {
                        id: entry_id,
                        original: pending_original.clone(),
                        translation: pending_translation.clone(),
                    });
                    if session.history.len() > MAX_HISTORY_ENTRIES {
                        let drop_count = session.history.len() - MAX_HISTORY_ENTRIES;
                        session.history.drain(..drop_count);
                    }
                    let audio_dur_ms = pcm_bytes_to_ms(active_pcm_len_bytes, recording_sample_rate);
                    let wall_begin = active_wall_begin_ms
                        .unwrap_or_else(|| elapsed_ms.saturating_sub(audio_dur_ms.max(800)));
                    if session.recorded_turns.len() < MAX_RECORDED_TURNS {
                        session.recorded_turns.push(RecordedTurn {
                            id: entry_id,
                            original: pending_original,
                            translation: pending_translation,
                            wall_begin_ms: wall_begin,
                            wall_end_ms: elapsed_ms.max(wall_begin),
                            pcm_offset_bytes: active_pcm_offset_bytes,
                            pcm_len_bytes: active_pcm_len_bytes,
                        });
                    }
                    session.original_text.clear();
                    session.translation_text.clear();
                }
                session.recorded_audio_ms =
                    pcm_bytes_to_ms(pcm_written_bytes, recording_sample_rate);
            }
        };
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedAudioSegment {
    leading_silence_bytes: u64,
    pcm_offset_bytes: u64,
    pcm_len_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExportPlan {
    cues: Vec<SubtitleCue>,
    audio_segments: Vec<PlannedAudioSegment>,
    total_audio_bytes: u64,
    total_duration_ms: u64,
}

fn format_turn_text(turn: &RecordedTurn, text_mode: LiveInterpretTextMode) -> String {
    let original = turn.original.trim();
    let translation = turn.translation.trim();
    match text_mode {
        LiveInterpretTextMode::TranslationOnly => {
            if !translation.is_empty() {
                translation.to_string()
            } else {
                original.to_string()
            }
        }
        LiveInterpretTextMode::Bilingual => match (original.is_empty(), translation.is_empty()) {
            (false, false) => format!("{original}\n{translation}"),
            (false, true) => original.to_string(),
            (true, false) => translation.to_string(),
            (true, true) => String::new(),
        },
    }
}

fn build_export_plan(
    turns: &[RecordedTurn],
    timeline_mode: LiveInterpretTimelineMode,
    text_mode: LiveInterpretTextMode,
    sample_rate: u32,
) -> ExportPlan {
    let effective_rate = sample_rate.max(8_000);
    let mut cues = Vec::with_capacity(turns.len());
    let mut audio_segments = Vec::with_capacity(turns.len());
    let mut audio_cursor_bytes: u64 = 0;
    let mut cursor_ms: u64 = 0;

    for turn in turns {
        let text = format_turn_text(turn, text_mode);
        let aligned_len = turn.pcm_len_bytes & !1;
        if text.is_empty() && aligned_len == 0 {
            continue;
        }

        let desired_begin_ms = match timeline_mode {
            LiveInterpretTimelineMode::Compact => {
                if cues.is_empty() && audio_segments.is_empty() {
                    0
                } else {
                    cursor_ms.saturating_add(COMPACT_TURN_GAP_MS)
                }
            }
            LiveInterpretTimelineMode::Realtime => turn.wall_begin_ms.max(cursor_ms),
        };

        if aligned_len > 0 {
            let target_offset_bytes = ms_to_pcm_bytes(desired_begin_ms, effective_rate);
            let leading_silence_bytes = target_offset_bytes.saturating_sub(audio_cursor_bytes);
            let actual_begin_bytes = audio_cursor_bytes.saturating_add(leading_silence_bytes);
            let actual_end_bytes = actual_begin_bytes.saturating_add(aligned_len);
            let actual_begin_ms = pcm_bytes_to_ms(actual_begin_bytes, effective_rate);
            let actual_end_ms =
                pcm_bytes_to_ms(actual_end_bytes, effective_rate).max(actual_begin_ms + 300);

            audio_segments.push(PlannedAudioSegment {
                leading_silence_bytes,
                pcm_offset_bytes: turn.pcm_offset_bytes,
                pcm_len_bytes: aligned_len,
            });
            audio_cursor_bytes = actual_end_bytes;
            cursor_ms = actual_end_ms;

            if !text.is_empty() {
                cues.push(SubtitleCue {
                    id: format!("turn-{}", turn.id),
                    begin_ms: actual_begin_ms as i64,
                    end_ms: actual_end_ms as i64,
                    text,
                    speaker_id: None,
                });
            }
        } else {
            let fallback_dur = match timeline_mode {
                LiveInterpretTimelineMode::Compact => turn
                    .wall_end_ms
                    .saturating_sub(turn.wall_begin_ms)
                    .clamp(800, 5_000),
                LiveInterpretTimelineMode::Realtime => {
                    turn.wall_end_ms.saturating_sub(turn.wall_begin_ms).max(800)
                }
            };
            let end_ms = desired_begin_ms.saturating_add(fallback_dur);
            cursor_ms = end_ms;
            cues.push(SubtitleCue {
                id: format!("turn-{}", turn.id),
                begin_ms: desired_begin_ms as i64,
                end_ms: end_ms as i64,
                text,
                speaker_id: None,
            });
        }
    }

    ExportPlan {
        cues,
        audio_segments,
        total_audio_bytes: audio_cursor_bytes,
        total_duration_ms: cursor_ms,
    }
}

fn format_plain_transcript(turns: &[RecordedTurn], text_mode: LiveInterpretTextMode) -> String {
    let blocks: Vec<String> = turns
        .iter()
        .map(|turn| format_turn_text(turn, text_mode))
        .filter(|text| !text.is_empty())
        .collect();
    if blocks.is_empty() {
        String::new()
    } else {
        blocks.join("\r\n\r\n") + "\r\n"
    }
}

fn write_wav_from_plan(
    pcm_source: &Path,
    dest: &Path,
    plan: &ExportPlan,
    sample_rate: u32,
) -> Result<(), String> {
    if plan.total_audio_bytes == 0 {
        return Err("当前会话没有可导出的译音数据。".into());
    }
    if plan.total_audio_bytes > (u32::MAX as u64 - 44) {
        return Err("导出音频超过标准 WAV 4GB 上限。".into());
    }
    let mut source = File::open(pcm_source).map_err(|e| format!("读取临时音频失败：{e}"))?;
    let source_len = source
        .metadata()
        .map(|m| m.len())
        .map_err(|e| format!("读取临时音频信息失败：{e}"))?;

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败：{e}"))?;
    }
    let file = File::create(dest).map_err(|e| format!("创建 WAV 文件失败：{e}"))?;
    let mut writer = BufWriter::new(file);

    let data_size = plan.total_audio_bytes as u32;
    let riff_size = 36u32.saturating_add(data_size);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&1u16.to_le_bytes()); // Mono
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes()); // BlockAlign
    header[34..36].copy_from_slice(&16u16.to_le_bytes()); // BitsPerSample
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_size.to_le_bytes());
    writer
        .write_all(&header)
        .map_err(|e| format!("写入 WAV 文件头失败：{e}"))?;

    let zeros = [0u8; 32 * 1024];
    for seg in &plan.audio_segments {
        let mut silence_left = seg.leading_silence_bytes;
        while silence_left > 0 {
            let chunk = (silence_left as usize).min(zeros.len());
            writer
                .write_all(&zeros[..chunk])
                .map_err(|e| format!("写入静音片段失败：{e}"))?;
            silence_left -= chunk as u64;
        }
        let available = source_len.saturating_sub(seg.pcm_offset_bytes);
        let to_copy = seg.pcm_len_bytes.min(available);
        if to_copy > 0 {
            source
                .seek(SeekFrom::Start(seg.pcm_offset_bytes))
                .map_err(|e| format!("定位临时音频失败：{e}"))?;
            let mut reader = (&mut source).take(to_copy);
            std::io::copy(&mut reader, &mut writer)
                .map_err(|e| format!("写入译音片段失败：{e}"))?;
        }
        let missing = seg.pcm_len_bytes.saturating_sub(to_copy);
        if missing > 0 {
            let mut pad_left = missing;
            while pad_left > 0 {
                let chunk = (pad_left as usize).min(zeros.len());
                writer
                    .write_all(&zeros[..chunk])
                    .map_err(|e| format!("补齐译音尾部失败：{e}"))?;
                pad_left -= chunk as u64;
            }
        }
    }
    writer
        .flush()
        .map_err(|e| format!("保存 WAV 文件失败：{e}"))?;
    Ok(())
}

fn strip_known_export_ext(path: &Path) -> PathBuf {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return path.to_path_buf();
    };
    if matches!(ext.to_ascii_lowercase().as_str(), "wav" | "srt" | "txt") {
        path.with_extension("")
    } else {
        path.to_path_buf()
    }
}

fn append_extension(base: &Path, ext: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(".");
    os.push(ext);
    PathBuf::from(os)
}

#[tauri::command]
pub(crate) fn export_live_interpret_recording(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    request: LiveInterpretExportRequest,
) -> Result<LiveInterpretExportResult, String> {
    let target = request.target_path.trim();
    if target.is_empty() {
        return Err("请先选择保存路径。".into());
    }

    let (turns, pcm_path, sample_rate) = {
        let session = state
            .live_interpret_runtime
            .session
            .lock()
            .map_err(|_| "同声传译状态锁失败".to_string())?;
        (
            session.recorded_turns.clone(),
            session.recording_pcm_path.clone(),
            session.recording_sample_rate.max(8_000),
        )
    };

    if turns.is_empty() {
        return Err("当前没有可导出的同声传译记录。".into());
    }

    let plan = build_export_plan(&turns, request.timeline_mode, request.text_mode, sample_rate);
    let has_pcm_file = pcm_path.as_ref().is_some_and(|p| p.exists()) && plan.total_audio_bytes > 0;
    let target_path = PathBuf::from(target);

    let mut planned_outputs: Vec<PathBuf> = Vec::new();
    match request.kind {
        LiveInterpretExportKind::Bundle => {
            let base = strip_known_export_ext(&target_path);
            if has_pcm_file {
                planned_outputs.push(append_extension(&base, "wav"));
            }
            if !plan.cues.is_empty() {
                planned_outputs.push(append_extension(&base, "srt"));
                planned_outputs.push(append_extension(&base, "txt"));
            }
        }
        LiveInterpretExportKind::Audio => {
            if !has_pcm_file {
                return Err("当前会话尚未录到译后音频，请先开始说话并完成同声传译。".into());
            }
            planned_outputs.push(target_path.clone());
        }
        LiveInterpretExportKind::Srt | LiveInterpretExportKind::Text => {
            if plan.cues.is_empty() {
                return Err("当前会话没有可导出的字幕文本。".into());
            }
            planned_outputs.push(target_path.clone());
        }
    }

    for path in &planned_outputs {
        if crate::commands::transcription::is_restricted_app_data_path(&app, path) {
            return Err("不能保存到应用内部数据目录，请选择其他位置。".into());
        }
    }

    let mut written_files: Vec<String> = Vec::new();
    match request.kind {
        LiveInterpretExportKind::Bundle => {
            let base = strip_known_export_ext(&target_path);
            if let Some(source_pcm) = pcm_path.as_ref().filter(|_| has_pcm_file) {
                let wav_path = append_extension(&base, "wav");
                write_wav_from_plan(source_pcm, &wav_path, &plan, sample_rate)?;
                written_files.push(wav_path.to_string_lossy().into_owned());
            }
            if !plan.cues.is_empty() {
                let srt_path = append_extension(&base, "srt");
                if let Some(parent) = srt_path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败：{e}"))?;
                }
                fs::write(&srt_path, to_srt(plan.cues.clone()))
                    .map_err(|e| format!("保存 SRT 字幕失败：{e}"))?;
                written_files.push(srt_path.to_string_lossy().into_owned());

                let txt_path = append_extension(&base, "txt");
                fs::write(&txt_path, format_plain_transcript(&turns, request.text_mode))
                    .map_err(|e| format!("保存文本记录失败：{e}"))?;
                written_files.push(txt_path.to_string_lossy().into_owned());
            }
        }
        LiveInterpretExportKind::Audio => {
            let source_pcm = pcm_path
                .as_ref()
                .ok_or_else(|| "临时译音文件不存在。".to_string())?;
            write_wav_from_plan(source_pcm, &target_path, &plan, sample_rate)?;
            written_files.push(target_path.to_string_lossy().into_owned());
        }
        LiveInterpretExportKind::Srt => {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败：{e}"))?;
            }
            fs::write(&target_path, to_srt(plan.cues.clone()))
                .map_err(|e| format!("保存 SRT 字幕失败：{e}"))?;
            written_files.push(target_path.to_string_lossy().into_owned());
        }
        LiveInterpretExportKind::Text => {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败：{e}"))?;
            }
            fs::write(
                &target_path,
                format_plain_transcript(&turns, request.text_mode),
            )
            .map_err(|e| format!("保存文本记录失败：{e}"))?;
            written_files.push(target_path.to_string_lossy().into_owned());
        }
    }

    Ok(LiveInterpretExportResult {
        files: written_files,
        turn_count: turns.len(),
        duration_ms: plan.total_duration_ms,
    })
}

#[tauri::command]
pub(crate) fn clear_live_interpret_history(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<LiveInterpretStateSnapshot, String> {
    {
        let mut session = state
            .live_interpret_runtime
            .session
            .lock()
            .map_err(|_| "同声传译状态锁失败".to_string())?;
        if !matches!(
            session.phase,
            LiveInterpretPhase::Idle | LiveInterpretPhase::Failed
        ) {
            return Err("请先停止同声传译，再清空当前记录。".into());
        }
        session.original_text.clear();
        session.translation_text.clear();
        session.history.clear();
        session.recorded_turns.clear();
        session.recorded_audio_ms = 0;
        session.error = None;
        remove_temp_pcm(&mut session.recording_pcm_path);
    }
    emit_state(&app);
    Ok(build_snapshot(&state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_turns() -> Vec<RecordedTurn> {
        // 24kHz 16-bit mono = 48,000 bytes/sec
        vec![
            RecordedTurn {
                id: 1,
                original: "大家好".into(),
                translation: "Hello everyone.".into(),
                wall_begin_ms: 1_500,
                wall_end_ms: 2_600,
                pcm_offset_bytes: 0,
                pcm_len_bytes: 48_000, // 1000ms
            },
            RecordedTurn {
                id: 2,
                original: "欢迎来到直播间".into(),
                translation: "Welcome to the stream.".into(),
                wall_begin_ms: 6_000,
                wall_end_ms: 7_500,
                pcm_offset_bytes: 48_000,
                pcm_len_bytes: 72_000, // 1500ms
            },
        ]
    }

    #[test]
    fn compact_timeline_packs_turns_with_fixed_gap_and_exact_audio_offsets() {
        let turns = sample_turns();
        let plan = build_export_plan(
            &turns,
            LiveInterpretTimelineMode::Compact,
            LiveInterpretTextMode::Bilingual,
            24_000,
        );

        assert_eq!(plan.cues.len(), 2);
        assert_eq!(plan.cues[0].begin_ms, 0);
        assert_eq!(plan.cues[0].end_ms, 1_000);
        assert_eq!(plan.cues[0].text, "大家好\nHello everyone.");

        // 250ms inter-turn gap
        assert_eq!(plan.cues[1].begin_ms, 1_250);
        assert_eq!(plan.cues[1].end_ms, 2_750);
        assert_eq!(plan.total_duration_ms, 2_750);
        assert_eq!(plan.audio_segments[0].leading_silence_bytes, 0);
        assert_eq!(plan.audio_segments[1].leading_silence_bytes, 12_000); // 250ms @ 24kHz * 2B
        assert_eq!(plan.total_audio_bytes, 48_000 + 12_000 + 72_000);
    }

    #[test]
    fn realtime_timeline_preserves_wall_clock_pauses_and_translation_only_text() {
        let turns = sample_turns();
        let plan = build_export_plan(
            &turns,
            LiveInterpretTimelineMode::Realtime,
            LiveInterpretTextMode::TranslationOnly,
            24_000,
        );

        assert_eq!(plan.cues[0].begin_ms, 1_500);
        assert_eq!(plan.cues[0].end_ms, 2_500);
        assert_eq!(plan.cues[0].text, "Hello everyone.");

        assert_eq!(plan.cues[1].begin_ms, 6_000);
        assert_eq!(plan.cues[1].end_ms, 7_500);
        assert_eq!(plan.cues[1].text, "Welcome to the stream.");

        // 1500ms leading silence + 1000ms audio + 3500ms silence + 1500ms audio = 7500ms
        assert_eq!(plan.audio_segments[0].leading_silence_bytes, 72_000);
        assert_eq!(plan.audio_segments[1].leading_silence_bytes, 168_000);
        assert_eq!(plan.total_audio_bytes, 360_000);
    }

    #[test]
    fn wav_writer_outputs_valid_header_and_exact_payload_size() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-live-interpret-test-{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let pcm_path = dir.join("source.pcm");
        let wav_path = dir.join("out.wav");

        let mut raw_pcm = vec![0u8; 48_000 + 72_000];
        raw_pcm[0..4].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        fs::write(&pcm_path, &raw_pcm).unwrap();

        let plan = build_export_plan(
            &sample_turns(),
            LiveInterpretTimelineMode::Compact,
            LiveInterpretTextMode::Bilingual,
            24_000,
        );
        write_wav_from_plan(&pcm_path, &wav_path, &plan, 24_000).unwrap();

        let wav = fs::read(&wav_path).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len() as u64, 44 + plan.total_audio_bytes);
        assert_eq!(&wav[44..48], &[0x12, 0x34, 0x56, 0x78]);

        let srt = to_srt(plan.cues);
        assert!(srt.contains("00:00:00,000 --> 00:00:01,000"));
        assert!(srt.contains("00:00:01,250 --> 00:00:02,750"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn none_audio_output_mode_disables_audio_in_start_payload() {
        let profile = ProviderProfile {
            keep_loaded: false,
            id: "bailian-livetranslate".into(),
            display_name: "阿里云百炼同声传译".into(),
            kind: "plugin:official.bailian-livetranslate".into(),
            enabled: true,
            capabilities: vec!["speech-translation".into()],
            auth_kind: "shared-builtin".into(),
            config: json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        };
        let customization = crate::providers::RequestCustomization::default();

        let mut prefs = LiveInterpretPrefs {
            audio_output_mode: "none".into(),
            ..LiveInterpretPrefs::default()
        };
        assert_eq!(prefs.normalized_audio_output_mode(), "none");
        assert!(!prefs.audio_output_enabled());
        let text_only = build_realtime_start_payload(
            &profile,
            "qwen3.8-livetranslate-flash-realtime",
            &prefs,
            &customization,
        );
        assert_eq!(text_only["outputAudio"], json!(false));

        prefs.audio_output_mode = "obsAudio".into();
        assert!(prefs.audio_output_enabled());
        let with_audio = build_realtime_start_payload(
            &profile,
            "qwen3.8-livetranslate-flash-realtime",
            &prefs,
            &customization,
        );
        assert_eq!(with_audio["outputAudio"], json!(true));
    }
}
