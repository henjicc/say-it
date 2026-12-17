//! 语音输入录音期间临时静音其他音频输出，避免背景音乐、视频或系统通知串入麦克风。
//!
//! - **Windows**：通过 WASAPI `IAudioSessionManager2` 逐会话静音默认播放设备上的其他进程会话
//!   （跳过当前进程 PID），既在 0ms 静音音乐/视频/浏览器/系统提示音，又让本应用的开始/结束提示音
//!   保持完全正常播放、且不触发硬件主静音开关的爆音或淡入延迟。
//! - **macOS**：CoreAudio 无公开按进程静音接口，作用于默认输出设备静音/音量回退；
//!   开启开始提示音时在听写层等开始提示音播完后再静音，避免吞掉起始音。
//!
//! 若录音前目标会话或系统本就处于静音状态，不做改动也不在结束时取消静音。
//! 静音状态通过带令牌的全局槽位与 RAII `SystemMuteGuard` 共同维护：
//! - 正常结束、取消、失败、会话覆盖时随守卫 Drop 立即恢复；
//! - 应用退出路径在 `RunEvent::Exit` 调用 `restore_system_mute_if_active()` 兜底恢复。

use crate::dlog;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq)]
struct SavedMuteState {
    #[cfg(windows)]
    device_id: Option<String>,
    #[cfg(windows)]
    muted_session_ids: Vec<String>,
    #[cfg(target_os = "macos")]
    mac: crate::macos_native::MacSavedMute,
    #[cfg(not(any(windows, target_os = "macos")))]
    _unsupported: (),
}

trait MuteBackend {
    type Saved: Clone;

    /// 尝试静音录音期间需要隔离的输出音频。
    /// - `Ok(Some(saved))`：本次由我们静音，结束时需按 `saved` 恢复；
    /// - `Ok(None)`：原本已静音或当前无其他音频会话需要改动，结束时不恢复；
    /// - `Err(err)`：系统音频接口不可用，记录日志但不阻断录音。
    fn mute(&self) -> Result<Option<Self::Saved>, String>;
    fn restore(&self, saved: Self::Saved) -> Result<(), String>;
}

struct ActiveMute<S> {
    token: u64,
    saved: S,
}

struct MuteController<B: MuteBackend> {
    backend: B,
    state: Mutex<ControllerState<B::Saved>>,
}

struct ControllerState<S> {
    next_token: u64,
    active: Option<ActiveMute<S>>,
}

impl<S> Default for ControllerState<S> {
    fn default() -> Self {
        Self {
            next_token: 0,
            active: None,
        }
    }
}

impl<B: MuteBackend> MuteController<B> {
    fn new(backend: B) -> Self {
        Self {
            backend,
            state: Mutex::new(ControllerState::default()),
        }
    }

    fn acquire(&self) -> Option<u64> {
        let mut guard = self.state.lock().ok()?;
        // 若上一会话的守卫尚未释放，沿用最初记录的恢复状态并推进令牌，
        // 避免把我们自己设置的静音误记为「原本已静音」，同时令旧守卫失效。
        if guard.active.is_some() {
            let token = guard.next_token.wrapping_add(1).max(1);
            guard.next_token = token;
            if let Some(active) = guard.active.as_mut() {
                active.token = token;
            }
            return Some(token);
        }
        match self.backend.mute() {
            Ok(Some(saved)) => {
                guard.next_token = guard.next_token.wrapping_add(1).max(1);
                let token = guard.next_token;
                guard.active = Some(ActiveMute { token, saved });
                Some(token)
            }
            Ok(None) => None,
            Err(error) => {
                dlog!("[system-mute] 静音输出音频失败：{error}");
                None
            }
        }
    }

    fn release_token(&self, token: u64) {
        let saved = self.state.lock().ok().and_then(|mut guard| {
            if guard.active.as_ref().is_some_and(|active| active.token == token) {
                guard.active.take().map(|active| active.saved)
            } else {
                None
            }
        });
        if let Some(saved) = saved {
            if let Err(error) = self.backend.restore(saved) {
                dlog!("[system-mute] 恢复系统音频输出失败：{error}");
            }
        }
    }

    fn restore_if_active(&self) {
        let saved = self
            .state
            .lock()
            .ok()
            .and_then(|mut guard| guard.active.take().map(|active| active.saved));
        if let Some(saved) = saved {
            if let Err(error) = self.backend.restore(saved) {
                dlog!("[system-mute] 退出时恢复系统音频输出失败：{error}");
            }
        }
    }
}

struct PlatformBackend;

impl MuteBackend for PlatformBackend {
    type Saved = SavedMuteState;

    fn mute(&self) -> Result<Option<Self::Saved>, String> {
        platform::mute()
    }

    fn restore(&self, saved: Self::Saved) -> Result<(), String> {
        platform::restore(saved)
    }
}

static CONTROLLER: OnceLock<MuteController<PlatformBackend>> = OnceLock::new();

fn controller() -> &'static MuteController<PlatformBackend> {
    CONTROLLER.get_or_init(|| MuteController::new(PlatformBackend))
}

/// 持有期间保持其他音频输出静音，Drop 时自动恢复。
#[derive(Debug)]
pub(crate) struct SystemMuteGuard {
    token: u64,
}

impl Drop for SystemMuteGuard {
    fn drop(&mut self) {
        controller().release_token(self.token);
    }
}

/// 当前平台静音是否会影响本应用自己的提示音输出。
/// Windows 走按进程会话静音（已跳过本进程），可 0ms 立即静音；
/// macOS 走设备级静音，开启开始提示音时需等起始音播完再静音，避免吞掉开始音。
pub(crate) fn system_mute_affects_own_cues() -> bool {
    cfg!(target_os = "macos")
}

/// 尝试在录音期间静音其他音频输出；若原本已静音或无需改动，返回 `None`。
pub(crate) fn acquire_system_mute() -> Option<SystemMuteGuard> {
    controller()
        .acquire()
        .map(|token| SystemMuteGuard { token })
}

/// 进程退出前兜底恢复可能仍处于激活状态的临时静音。
pub(crate) fn restore_system_mute_if_active() {
    if let Some(ctrl) = CONTROLLER.get() {
        ctrl.restore_if_active();
    }
}

#[cfg(windows)]
mod platform {
    use super::SavedMuteState;
    use std::collections::HashSet;
    use windows::core::{Interface, PCWSTR, PWSTR};
    use windows::Win32::Media::Audio::{
        eConsole, eRender, AudioSessionStateExpired, IAudioSessionControl2,
        IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    struct ComScope(bool);

    impl ComScope {
        fn enter() -> Self {
            Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn take_co_string(raw: PWSTR) -> Option<String> {
        let text = unsafe { raw.to_string().ok() };
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        text
    }

    fn enumerator() -> Result<IMMDeviceEnumerator, String> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|error| format!("初始化 WASAPI 设备枚举器失败：{error}"))
    }

    fn device_id(device: &IMMDevice) -> Option<String> {
        unsafe { device.GetId().ok() }.and_then(take_co_string)
    }

    fn session_enumerator(device: &IMMDevice) -> Result<IAudioSessionEnumerator, String> {
        let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|error| format!("获取音频会话管理器失败：{error}"))?;
        unsafe { manager.GetSessionEnumerator() }
            .map_err(|error| format!("枚举音频会话失败：{error}"))
    }

    pub(super) fn mute() -> Result<Option<SavedMuteState>, String> {
        let _com = ComScope::enter();
        let enumerator = enumerator()?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|error| format!("获取默认播放设备失败：{error}"))?;
        let sessions = session_enumerator(&device)?;
        let count = unsafe { sessions.GetCount() }
            .map_err(|error| format!("读取音频会话数量失败：{error}"))?;
        let own_pid = std::process::id();
        let mut muted_session_ids = Vec::new();

        for idx in 0..count {
            let Ok(control) = (unsafe { sessions.GetSession(idx) }) else {
                continue;
            };
            if unsafe { control.GetState() }.ok() == Some(AudioSessionStateExpired) {
                continue;
            }
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // 保留说吧！自身进程音频，让开始/结束提示音保持清晰可听。
            if unsafe { control2.GetProcessId() }.ok() == Some(own_pid) {
                continue;
            }
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let already_muted = unsafe { volume.GetMute() }
                .map(|v| v.as_bool())
                .unwrap_or(true);
            if already_muted {
                continue;
            }
            let Some(instance_id) = unsafe { control2.GetSessionInstanceIdentifier().ok() }
                .and_then(take_co_string)
            else {
                continue;
            };
            if unsafe { volume.SetMute(true, std::ptr::null()) }.is_ok() {
                muted_session_ids.push(instance_id);
            }
        }

        if muted_session_ids.is_empty() {
            return Ok(None);
        }
        Ok(Some(SavedMuteState {
            device_id: device_id(&device),
            muted_session_ids,
        }))
    }

    pub(super) fn restore(saved: SavedMuteState) -> Result<(), String> {
        if saved.muted_session_ids.is_empty() {
            return Ok(());
        }
        let _com = ComScope::enter();
        let enumerator = enumerator()?;
        let device = saved
            .device_id
            .as_deref()
            .and_then(|id| {
                let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())).ok() }
            })
            .or_else(|| unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok() })
            .ok_or_else(|| "未找到可恢复静音状态的播放设备".to_string())?;
        let sessions = session_enumerator(&device)?;
        let count = unsafe { sessions.GetCount() }
            .map_err(|error| format!("读取音频会话数量失败：{error}"))?;
        let targets: HashSet<&str> = saved.muted_session_ids.iter().map(String::as_str).collect();

        for idx in 0..count {
            let Ok(control) = (unsafe { sessions.GetSession(idx) }) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Some(instance_id) = unsafe { control2.GetSessionInstanceIdentifier().ok() }
                .and_then(take_co_string)
            else {
                continue;
            };
            if !targets.contains(instance_id.as_str()) {
                continue;
            }
            if let Ok(volume) = control.cast::<ISimpleAudioVolume>() {
                let _ = unsafe { volume.SetMute(false, std::ptr::null()) };
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::SavedMuteState;

    pub(super) fn mute() -> Result<Option<SavedMuteState>, String> {
        crate::macos_native::acquire_system_mute()
            .map(|saved| saved.map(|mac| SavedMuteState { mac }))
    }

    pub(super) fn restore(saved: SavedMuteState) -> Result<(), String> {
        crate::macos_native::restore_system_mute(saved.mac)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::SavedMuteState;

    pub(super) fn mute() -> Result<Option<SavedMuteState>, String> {
        Ok(None)
    }

    pub(super) fn restore(_saved: SavedMuteState) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct FakeBackend {
        muted: AtomicBool,
        fail_mute: AtomicBool,
        mute_calls: AtomicUsize,
        restore_calls: AtomicUsize,
    }

    impl FakeBackend {
        fn new(initially_muted: bool) -> Self {
            Self {
                muted: AtomicBool::new(initially_muted),
                fail_mute: AtomicBool::new(false),
                mute_calls: AtomicUsize::new(0),
                restore_calls: AtomicUsize::new(0),
            }
        }
    }

    impl MuteBackend for FakeBackend {
        type Saved = &'static str;

        fn mute(&self) -> Result<Option<Self::Saved>, String> {
            self.mute_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_mute.load(Ordering::SeqCst) {
                return Err("mock audio error".into());
            }
            if self.muted.swap(true, Ordering::SeqCst) {
                return Ok(None);
            }
            Ok(Some("default-output"))
        }

        fn restore(&self, _saved: Self::Saved) -> Result<(), String> {
            self.restore_calls.fetch_add(1, Ordering::SeqCst);
            self.muted.store(false, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn mutes_and_restores_when_unmuted_beforehand() {
        let ctrl = MuteController::new(FakeBackend::new(false));
        let token = ctrl.acquire().expect("应成功静音并返回令牌");
        assert!(ctrl.backend.muted.load(Ordering::SeqCst));
        assert_eq!(ctrl.backend.mute_calls.load(Ordering::SeqCst), 1);

        ctrl.release_token(token);
        assert!(!ctrl.backend.muted.load(Ordering::SeqCst));
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn preserves_existing_system_mute_state() {
        let ctrl = MuteController::new(FakeBackend::new(true));
        assert!(ctrl.acquire().is_none(), "原本已静音时不应返回恢复令牌");
        assert!(ctrl.backend.muted.load(Ordering::SeqCst));
        ctrl.restore_if_active();
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 0);
        assert!(ctrl.backend.muted.load(Ordering::SeqCst));
    }

    #[test]
    fn overlapping_acquire_invalidates_stale_token_and_keeps_original_restore() {
        let ctrl = MuteController::new(FakeBackend::new(false));
        let first = ctrl.acquire().expect("第一次应静音");
        let second = ctrl.acquire().expect("重叠获取应沿用已有静音并推进令牌");
        assert_ne!(first, second);
        assert_eq!(ctrl.backend.mute_calls.load(Ordering::SeqCst), 1);

        // 旧会话守卫释放不得提前解除新会话的静音。
        ctrl.release_token(first);
        assert!(ctrl.backend.muted.load(Ordering::SeqCst));
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 0);

        ctrl.release_token(second);
        assert!(!ctrl.backend.muted.load(Ordering::SeqCst));
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn exit_cleanup_restores_once_and_makes_later_release_noop() {
        let ctrl = MuteController::new(FakeBackend::new(false));
        let token = ctrl.acquire().unwrap();
        ctrl.restore_if_active();
        assert!(!ctrl.backend.muted.load(Ordering::SeqCst));
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 1);

        ctrl.release_token(token);
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn backend_error_is_non_fatal() {
        let backend = FakeBackend::new(false);
        backend.fail_mute.store(true, Ordering::SeqCst);
        let ctrl = MuteController::new(backend);
        assert!(ctrl.acquire().is_none());
        assert_eq!(ctrl.backend.restore_calls.load(Ordering::SeqCst), 0);
    }
}
