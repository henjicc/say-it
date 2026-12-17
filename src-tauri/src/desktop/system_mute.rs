//! 语音输入录音期间临时静音系统默认输出，避免背景音乐、视频或系统通知串入麦克风。
//!
//! 跨平台均作用于默认播放设备（Windows 用 WASAPI `IAudioEndpointVolume`，macOS 用 CoreAudio
//! 输出设备静音/音量回退）；不操作 Windows 音量合成器的逐软件静音，避免多会话分组联动或流实例切换
//! 导致个别软件在结束后残留永久静音。开启开始提示音时，听写层等开始提示音播完后再静音，避免吞掉起始音。
//!
//! 若录音前电脑本就处于静音状态，不做改动也不在结束时取消静音。
//! 静音状态通过带令牌的全局槽位与 RAII `SystemMuteGuard` 共同维护：
//! - 正常结束、取消、失败、会话覆盖时随守卫 Drop 立即恢复；
//! - 应用退出路径在 `RunEvent::Exit` 调用 `restore_system_mute_if_active()` 兜底恢复。

use crate::dlog;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq)]
struct SavedMuteState {
    #[cfg(windows)]
    device_id: Option<String>,
    #[cfg(target_os = "macos")]
    mac: crate::macos_native::MacSavedMute,
    #[cfg(not(any(windows, target_os = "macos")))]
    _unsupported: (),
}

trait MuteBackend {
    type Saved: Clone;

    /// 尝试静音系统默认输出。
    /// - `Ok(Some(saved))`：本次由我们静音，结束时需按 `saved` 恢复；
    /// - `Ok(None)`：原本已静音或无需改动，结束时不恢复；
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
        // 持锁完成系统恢复，确保与下一次 acquire 严格串行：
        // 避免新会话在旧会话尚未取消静音时误判为「原本已静音」随后又被旧会话解除静音。
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let saved = if guard.active.as_ref().is_some_and(|active| active.token == token) {
            guard.active.take().map(|active| active.saved)
        } else {
            None
        };
        if let Some(saved) = saved {
            if let Err(error) = self.backend.restore(saved) {
                dlog!("[system-mute] 恢复系统音频输出失败：{error}");
            }
        }
    }

    fn restore_if_active(&self) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if let Some(active) = guard.active.take() {
            if let Err(error) = self.backend.restore(active.saved) {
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

/// 持有期间保持系统默认输出静音，Drop 时自动恢复。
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
/// Windows 与 macOS 均走默认输出设备静音，开启开始提示音时需等起始音播完再静音，避免吞掉开始音。
pub(crate) fn system_mute_affects_own_cues() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// 尝试在录音期间静音系统默认输出；若原本已静音或系统接口不可用，返回 `None`。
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
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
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

    fn enumerator() -> Result<IMMDeviceEnumerator, String> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|error| format!("初始化 WASAPI 设备枚举器失败：{error}"))
    }

    fn device_id(device: &IMMDevice) -> Option<String> {
        unsafe {
            let raw = device.GetId().ok()?;
            let text = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0.cast()));
            text
        }
    }

    fn endpoint_volume(device: &IMMDevice) -> Result<IAudioEndpointVolume, String> {
        unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|error| format!("获取输出设备音量控制接口失败：{error}"))
    }

    pub(super) fn mute() -> Result<Option<SavedMuteState>, String> {
        let _com = ComScope::enter();
        let enumerator = enumerator()?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|error| format!("获取默认播放设备失败：{error}"))?;
        let volume = endpoint_volume(&device)?;
        let already_muted = unsafe { volume.GetMute() }
            .map_err(|error| format!("读取当前静音状态失败：{error}"))?
            .as_bool();
        if already_muted {
            return Ok(None);
        }
        let saved_id = device_id(&device);
        unsafe { volume.SetMute(true, std::ptr::null()) }
            .map_err(|error| format!("设置系统静音失败：{error}"))?;
        Ok(Some(SavedMuteState {
            device_id: saved_id,
        }))
    }

    pub(super) fn restore(saved: SavedMuteState) -> Result<(), String> {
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
        let volume = endpoint_volume(&device)?;
        unsafe { volume.SetMute(false, std::ptr::null()) }
            .map_err(|error| format!("取消系统静音失败：{error}"))?;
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

    #[test]
    fn concurrent_acquire_waits_for_restore_to_finish() {
        use std::sync::{Arc, Barrier};
        use std::time::Duration;

        struct SlowRestoreBackend {
            muted: AtomicBool,
            entered_restore: Barrier,
        }

        impl MuteBackend for SlowRestoreBackend {
            type Saved = &'static str;

            fn mute(&self) -> Result<Option<Self::Saved>, String> {
                if self.muted.swap(true, Ordering::SeqCst) {
                    return Ok(None);
                }
                Ok(Some("default-output"))
            }

            fn restore(&self, _saved: Self::Saved) -> Result<(), String> {
                self.entered_restore.wait();
                // 模拟系统音频接口恢复耗时；若未串行化，另一线程会在此时误判已静音。
                std::thread::sleep(Duration::from_millis(30));
                self.muted.store(false, Ordering::SeqCst);
                Ok(())
            }
        }

        let ctrl = Arc::new(MuteController::new(SlowRestoreBackend {
            muted: AtomicBool::new(false),
            entered_restore: Barrier::new(2),
        }));
        let first = ctrl.acquire().expect("首次应成功静音");

        let ctrl_release = Arc::clone(&ctrl);
        let release_handle = std::thread::spawn(move || ctrl_release.release_token(first));

        // 等释放线程进入 restore 后再立即发起下一次 acquire。
        ctrl.backend.entered_restore.wait();
        let second = ctrl
            .acquire()
            .expect("释放完成后再次获取应重新静音，不得误判为原本已静音");
        release_handle.join().unwrap();
        assert!(
            ctrl.backend.muted.load(Ordering::SeqCst),
            "并发释放在先、重获取在后，最终系统必须保持静音"
        );

        // 收尾释放需绕过双人 barrier：直接验证 token 确实被记录为活跃态。
        let active_token = ctrl.state.lock().unwrap().active.as_ref().map(|a| a.token);
        assert_eq!(active_token, Some(second));
    }
}
