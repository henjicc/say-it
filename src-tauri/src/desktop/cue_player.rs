//! 听写提示音的原生播放。
//!
//! 提示音要和指示器同一时刻出现：在 Rust 里直接播放，不经过「派发事件 → WebView → Web Audio」
//! 这条有延迟的链路，也不依赖主窗口是否还开着。
//! 输出流打开后一直输出静音，提示音只往里写样本：每次提示都临时打开、关闭输出设备
//! （系统 PlaySound 和临时 CPAL 流都是这样）会在部分音箱上于开始和结束处发出「呲啦」声。
//! 常驻会让系统认为一直有音频在播放（阻止空闲自动睡眠、蓝牙设备不待机），所以保持多久由用户设置；
//! 不保持时只在提示音前后打开，播完稍后自动关闭。
//! 仅 Windows 与 macOS 启用原生同步播放；其他平台和解析不了的自定义文件返回 false，
//! 由调用方交给 WebView 播放 `ui/public/cues/` 下的同一批文件；交给输出流后不再回退，设备打不开时表现为静音。

use crate::prelude::*;

mod audio;
pub(crate) use audio::CueHold;
#[cfg(any(windows, target_os = "macos"))]
use audio::{output, pcm16_wav_to_mono, BUILTIN_CUES};

#[cfg(any(windows, target_os = "macos"))]
fn load_cue_pcm(app: &tauri::AppHandle, kind: &str, which: &str) -> Option<(Vec<f32>, u32)> {
    if let Some((_, wav)) = BUILTIN_CUES.iter().find(|(id, _)| *id == kind) {
        pcm16_wav_to_mono(wav)
    } else if kind == "custom" {
        custom_cue_path(app, which)
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| pcm16_wav_to_mono(&bytes))
    } else {
        None
    }
}

/// 已交给常驻输出流播放返回 true；返回 false 时调用方应改由 WebView 播放。
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn play_native_cue(app: &tauri::AppHandle, kind: &str, which: &str) -> bool {
    match load_cue_pcm(app, kind, which) {
        Some((samples, rate)) => output::play(samples, rate, None),
        None => false,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn play_native_cue(_app: &tauri::AppHandle, _kind: &str, _which: &str) -> bool {
    false
}

/// 播放原生提示音并在样本真正写入已就绪输出流后通过 oneshot 返回实际播放时长；
/// 返回 `None` 表示当前平台或音色不支持原生播放，调用方应改由 WebView 播放。
/// 若输出设备打开失败，发送端会被直接丢弃，接收方立刻得知无需继续等待。
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn play_native_cue_notifying(
    app: &tauri::AppHandle,
    kind: &str,
    which: &str,
) -> Option<tokio::sync::oneshot::Receiver<Duration>> {
    let (samples, rate) = load_cue_pcm(app, kind, which)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    output::play(samples, rate, Some(tx)).then_some(rx)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn play_native_cue_notifying(
    _app: &tauri::AppHandle,
    _kind: &str,
    _which: &str,
) -> Option<tokio::sync::oneshot::Receiver<Duration>> {
    None
}

/// 按设置打开或关闭提示音输出流；`enabled` 为 false 时立即关闭。
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn configure_cue_output(enabled: bool, hold: CueHold) {
    output::configure(enabled, hold);
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn configure_cue_output(_enabled: bool, _hold: CueHold) {}

/// 即将播放提示音前提前打开输出流，让提示音不必在播放瞬间等待设备冷开。
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn warm_cue_output() {
    output::warm();
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn warm_cue_output() {}

#[cfg(any(windows, target_os = "macos"))]
fn custom_cue_path(app: &tauri::AppHandle, which: &str) -> Option<PathBuf> {
    let state = app.state::<crate::state::RuntimeState>();
    let settings = state.app_settings.lock().ok()?;
    let file = if which == "start" {
        settings.custom_cue_start.clone()
    } else {
        settings.custom_cue_end.clone()
    }?;
    drop(settings);
    Some(crate::application::data_root::data_root(app).ok()?.join(file.relative_path))
}
