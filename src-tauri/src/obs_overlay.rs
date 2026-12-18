mod server;
use serde::Serialize;
pub(crate) use server::*;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicU16, Ordering},
    sync::Arc,
};
use uuid::Uuid;

use crate::{persistence::save_persisted_state, state::RuntimeState};

static ACTIVE_OBS_OVERLAY_PORT: AtomicU16 = AtomicU16::new(OBS_OVERLAY_PORT);

pub(crate) fn is_obs_overlay_port(port: u16) -> bool {
    port == OBS_OVERLAY_PORT || port == ACTIVE_OBS_OVERLAY_PORT.load(Ordering::Relaxed)
}
pub(crate) fn ensure_obs_overlay_settings(
    state: &tauri::State<'_, RuntimeState>,
) -> Result<bool, String> {
    let mut settings = state
        .obs_overlay_settings
        .lock()
        .map_err(|_| "OBS overlay settings lock failed".to_string())?;
    let mut changed = false;
    if settings.port == 0 {
        settings.port = OBS_OVERLAY_PORT;
        changed = true;
    }
    if settings.token.trim().is_empty() {
        settings.token = Uuid::new_v4().simple().to_string();
        changed = true;
    }
    if settings.obs_host.trim().is_empty() {
        settings.obs_host = default_obs_host();
        changed = true;
    }
    if settings.obs_port == 0 {
        settings.obs_port = default_obs_port();
        changed = true;
    }
    if settings.obs_canvas_width == 0 {
        settings.obs_canvas_width = default_obs_canvas_width();
        changed = true;
    }
    if settings.obs_canvas_height == 0 {
        settings.obs_canvas_height = default_obs_canvas_height();
        changed = true;
    }
    Ok(changed)
}

pub(crate) fn start_obs_overlay_server(
    state: &tauri::State<'_, RuntimeState>,
) -> Result<(), String> {
    if state.obs_overlay_runtime.started.load(Ordering::Relaxed) {
        return Ok(());
    }
    let settings = state
        .obs_overlay_settings
        .lock()
        .map_err(|_| "OBS overlay settings lock failed".to_string())?
        .clone();
    let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), settings.port);
    let std_listener = match std::net::TcpListener::bind(address) {
        Ok(listener) => listener,
        Err(error) => {
            let message = format!("本地 OBS 字幕服务无法监听 {address}：{error}");
            if let Ok(mut guard) = state.obs_overlay_runtime.error.lock() {
                *guard = Some(message.clone());
            }
            return Err(message);
        }
    };
    std_listener
        .set_nonblocking(true)
        .map_err(|error| format!("设置 OBS 字幕服务为非阻塞模式失败：{error}"))?;
    ACTIVE_OBS_OVERLAY_PORT.store(settings.port, Ordering::Relaxed);
    let started_flag = state.obs_overlay_runtime.started.clone();
    let error_slot = state.obs_overlay_runtime.error.clone();
    let app = state.obs_overlay_runtime.router(&settings);
    tauri::async_runtime::spawn(async move {
        // Tokio listener registration requires an active runtime context. Tauri's setup hook is
        // synchronous, so perform the conversion inside the task managed by Tauri's async runtime.
        let listener = match tokio::net::TcpListener::from_std(std_listener) {
            Ok(listener) => listener,
            Err(error) => {
                if let Ok(mut guard) = error_slot.lock() {
                    *guard = Some(format!("注册 OBS 字幕监听失败：{error}"));
                }
                return;
            }
        };
        if let Ok(mut guard) = error_slot.lock() {
            *guard = None;
        }
        started_flag.store(true, Ordering::Release);
        if let Err(error) = axum::serve(listener, app).await {
            if let Ok(mut guard) = error_slot.lock() {
                *guard = Some(format!("OBS 字幕服务异常退出：{error}"));
            }
        }
        started_flag.store(false, Ordering::Release);
    });
    Ok(())
}

pub(crate) fn overlay_status(state: &RuntimeState) -> Result<ObsOverlayStatus, String> {
    let settings = state
        .obs_overlay_settings
        .lock()
        .map_err(|_| "OBS overlay settings lock failed".to_string())?
        .clone();
    let error = state
        .obs_overlay_runtime
        .error
        .lock()
        .map_err(|_| "OBS overlay server status lock failed".to_string())?
        .clone();
    Ok(ObsOverlayStatus {
        ready: state.obs_overlay_runtime.started.load(Ordering::Relaxed) && error.is_none(),
        connected: state.obs_overlay_runtime.snapshot_tx.receiver_count() > 0,
        url: overlay_url(&settings),
        installed: settings.input_uuid.is_some() && settings.scene_uuid.is_some(),
        source_name: settings.source_name,
        error,
    })
}

pub(crate) fn interpret_audio_status(
    state: &RuntimeState,
) -> Result<ObsInterpretAudioStatus, String> {
    let settings = state
        .obs_overlay_settings
        .lock()
        .map_err(|_| "OBS overlay settings lock failed".to_string())?
        .clone();
    let error = state
        .obs_overlay_runtime
        .error
        .lock()
        .map_err(|_| "OBS overlay server status lock failed".to_string())?
        .clone();
    Ok(ObsInterpretAudioStatus {
        ready: state.obs_overlay_runtime.started.load(Ordering::Relaxed) && error.is_none(),
        connected: state
            .obs_overlay_runtime
            .interpret_audio_tx
            .receiver_count()
            > 0,
        url: interpret_audio_url(&settings),
        installed: settings.interpret_audio_input_uuid.is_some()
            && settings.interpret_audio_scene_uuid.is_some(),
        source_name: settings.interpret_audio_source_name,
        error,
    })
}

/// 广播同声传译的 24 kHz 单声道 16-bit LE PCM 帧到所有已连接的 OBS 译音浏览器源。
/// 帧首 4 字节为小端 u32 采样率，紧接原始 PCM16 字节。
pub(crate) fn publish_interpret_audio_pcm16(state: &RuntimeState, sample_rate: u32, pcm16: &[u8]) {
    if pcm16.is_empty()
        || state
            .obs_overlay_runtime
            .interpret_audio_tx
            .receiver_count()
            == 0
    {
        return;
    }
    let mut frame = Vec::with_capacity(4 + pcm16.len());
    frame.extend_from_slice(&sample_rate.to_le_bytes());
    frame.extend_from_slice(pcm16);
    let _ = state
        .obs_overlay_runtime
        .interpret_audio_tx
        .send(Arc::new(frame));
}

pub(crate) fn publish_overlay_snapshot(state: &RuntimeState, snapshot: ObsOverlaySnapshot) {
    state.obs_overlay_runtime.snapshot_tx.send_replace(snapshot);
}

pub(crate) fn save_obs_overlay_settings(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    settings: ObsOverlaySettings,
) -> Result<(), String> {
    {
        let mut guard = state
            .obs_overlay_settings
            .lock()
            .map_err(|_| "OBS overlay settings lock failed".to_string())?;
        *guard = settings;
    }
    save_persisted_state(app, state)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsOverlayStatus {
    pub(crate) ready: bool,
    pub(crate) connected: bool,
    pub(crate) url: String,
    pub(crate) installed: bool,
    pub(crate) source_name: Option<String>,
    pub(crate) error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsInterpretAudioStatus {
    pub(crate) ready: bool,
    pub(crate) connected: bool,
    pub(crate) url: String,
    pub(crate) installed: bool,
    pub(crate) source_name: Option<String>,
    pub(crate) error: Option<String>,
}
