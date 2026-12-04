use crate::application::audio_session::AudioLease;
use crate::prelude::*;
use crate::state::*;

const UNSUPPORTED: &str = "当前平台尚未实现系统音频采集；请改用麦克风输入";

#[tauri::command(async)]
pub(crate) fn start_backend_system_audio(
    _device_name: Option<String>,
    _state: tauri::State<'_, RuntimeState>,
) -> Result<BackendMicStartResponse, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn start_backend_system_audio_inner(
    _device_name: Option<String>,
    _state: &RuntimeState,
    _lease: &AudioLease,
) -> Result<BackendMicStartResponse, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn attach_backend_system_audio_to_asr_inner(
    _session_id: &str,
    _state: &RuntimeState,
) -> Result<BackendMicAttachResponse, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn attach_backend_system_audio_raw_inner(
    _state: &RuntimeState,
) -> Result<(BackendMicAttachResponse, RawAudioReceiver), String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn pause_backend_system_audio_inner(
    _state: &RuntimeState,
    _lease: &AudioLease,
) -> Result<(), String> {
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn release_backend_system_audio(
    state: tauri::State<'_, RuntimeState>,
) -> Result<(), String> {
    let lease = state
        .legacy_audio_lease
        .lock()
        .map_err(|_| "音频会话锁失败")?
        .take();
    let Some(lease) = lease.filter(|lease| state.audio_session.holds(lease)) else {
        return Ok(());
    };
    release_backend_system_audio_inner(&state, &lease)?;
    let _ = state.audio_session.release(&lease);
    Ok(())
}

pub(crate) fn release_backend_system_audio_inner(
    state: &RuntimeState,
    lease: &AudioLease,
) -> Result<(), String> {
    if !state.audio_session.holds(lease) {
        return Ok(());
    }
    let mut guard = state
        .backend_system_audio
        .lock()
        .map_err(|_| "Backend system audio lock failed".to_string())?;
    guard.session_id = None;
    guard.tx = None;
    guard.raw_txs.clear();
    guard.pending.clear();
    guard.buffer.clear();
    guard.last_rms = 0.0;
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn get_backend_system_audio_level(
    _state: tauri::State<'_, RuntimeState>,
) -> Result<f32, String> {
    Ok(0.0)
}
