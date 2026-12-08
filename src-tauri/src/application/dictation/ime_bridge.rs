//! 听写终稿与内置输入法原生上屏的双轨自动降级控制器。
//!
//! - 录音期间的实时识别预览统一在「说吧原生悬浮胶囊」展示，绝不往目标输入框写入未定 TSF 组合串，
//!   避免 Chromium/Electron 等宿主在切窗失焦时强行固化半截未润色文本造成重复粘贴。
//! - 松手润色完成后：
//!   - 轨道 A（`NativeIme`）：若当前前台仍处于原绑定的非密码框说吧输入法会话且终稿为单行，
//!     直接通过 TSF 原生 `CommitText` 落字，全程不覆写系统剪贴板；
//!   - 轨道 B（`Clipboard`）：若含换行、焦点已切走或原生提交失败，无缝回退至 `inject_text_with_policy`。

use std::sync::Arc;

use crate::ime::session::ImeCommitBridge;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeliveryTrack {
    NativeIme,
    Clipboard,
}

pub(super) struct VoiceImeController {
    track: DeliveryTrack,
    bridge: Arc<dyn ImeCommitBridge>,
    target_hwnd: Option<u64>,
    bound_session_id: Option<u64>,
}

impl VoiceImeController {
    pub(super) fn new(
        bridge: Arc<dyn ImeCommitBridge>,
        target_hwnd: Option<u64>,
        allow_native: bool,
    ) -> Self {
        let bound_session_id = if allow_native {
            bridge.active_ime_session_for_foreground(target_hwnd)
        } else {
            None
        };
        let track = if bound_session_id.is_some() {
            DeliveryTrack::NativeIme
        } else {
            DeliveryTrack::Clipboard
        };
        Self {
            track,
            bridge,
            target_hwnd,
            bound_session_id,
        }
    }

    #[cfg(test)]
    pub(super) fn track(&self) -> DeliveryTrack {
        self.track
    }

    pub(super) fn is_native(&self) -> bool {
        self.track == DeliveryTrack::NativeIme && self.bound_session_id.is_some()
    }

    /// 尝试经轨道 A 原生提交最终润色文本（不触碰剪贴板）。
    /// - 若最终文本包含换行（`\n`/`\r`），Chromium/Electron 等宿主的 TSF `SetText` 会截断首行之后的内容，
    ///   降级返回 `Ok(false)` 交由轨道 B 剪贴板粘贴完整多行文本；
    /// - `Ok(true)`：已原生提交完成，调用方无需再走剪贴板粘贴；
    /// - `Ok(false)`：当前不在轨道 A、含换行需走剪贴板或原绑定会话已切换，调用方无缝走轨道 B；
    /// - `Err(msg)`：原生提交失败（已自动降级为轨道 B），调用方记日志并立即降级走轨道 B。
    pub(super) fn try_commit(&mut self, final_text: &str) -> Result<bool, String> {
        if self.track != DeliveryTrack::NativeIme {
            return Ok(false);
        }
        let Some(sid) = self.bound_session_id else {
            self.track = DeliveryTrack::Clipboard;
            return Ok(false);
        };
        if final_text.is_empty() {
            return Ok(true);
        }
        if final_text.contains('\n') || final_text.contains('\r') {
            self.track = DeliveryTrack::Clipboard;
            return Ok(false);
        }
        if !self
            .bridge
            .is_ime_session_active_for_foreground(sid, self.target_hwnd)
        {
            self.track = DeliveryTrack::Clipboard;
            return Ok(false);
        }
        match self.bridge.commit_voice_text(sid, final_text) {
            Ok(()) => Ok(true),
            Err(err) => {
                self.track = DeliveryTrack::Clipboard;
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Mutex;

    struct MockBridge {
        active: AtomicBool,
        focused_sid: AtomicU64,
        expected_hwnd: Mutex<Option<u64>>,
        fail_commit: AtomicBool,
        events: Mutex<Vec<String>>,
    }

    impl MockBridge {
        fn new(active: bool, sid: u64, hwnd: Option<u64>) -> Arc<Self> {
            Arc::new(Self {
                active: AtomicBool::new(active),
                focused_sid: AtomicU64::new(sid),
                expected_hwnd: Mutex::new(hwnd),
                fail_commit: AtomicBool::new(false),
                events: Mutex::new(Vec::new()),
            })
        }

        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
    }

    impl ImeCommitBridge for MockBridge {
        fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64> {
            if !self.active.load(Ordering::Acquire) {
                return None;
            }
            let sid = self.focused_sid.load(Ordering::Acquire);
            if sid == 0 {
                return None;
            }
            let expected = *self.expected_hwnd.lock().unwrap();
            let matched = match (expected, foreground_hwnd) {
                (Some(e), Some(fg)) => e == fg,
                _ => true,
            };
            matched.then_some(sid)
        }

        fn is_ime_session_active_for_foreground(
            &self,
            session_id: u64,
            foreground_hwnd: Option<u64>,
        ) -> bool {
            self.active_ime_session_for_foreground(foreground_hwnd) == Some(session_id)
        }

        fn push_voice_composition(
            &self,
            session_id: u64,
            text: &str,
            cursor: i32,
        ) -> Result<(), String> {
            self.events
                .lock()
                .unwrap()
                .push(format!("sid{session_id}:comp:{text}:{cursor}"));
            Ok(())
        }

        fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String> {
            if self.fail_commit.load(Ordering::Acquire)
                || !self.active.load(Ordering::Acquire)
                || self.focused_sid.load(Ordering::Acquire) != session_id
            {
                return Err("commit failed".into());
            }
            self.events
                .lock()
                .unwrap()
                .push(format!("sid{session_id}:commit:{text}"));
            Ok(())
        }

        fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String> {
            self.events
                .lock()
                .unwrap()
                .push(format!("sid{session_id}:cancel"));
            Ok(())
        }
    }

    #[test]
    fn track_a_commits_single_line_natively_without_touching_composition() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        assert_eq!(ctrl.track(), DeliveryTrack::NativeIme);
        assert_eq!(ctrl.try_commit("你好，世界！").unwrap(), true);
        assert_eq!(bridge.events(), vec!["sid1:commit:你好，世界！"]);
    }

    #[test]
    fn focus_switch_or_disconnect_falls_back_to_clipboard_cleanly() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);

        bridge.focused_sid.store(2, Ordering::Release);
        assert_eq!(ctrl.try_commit("完整文本").unwrap(), false);
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert!(bridge.events().is_empty());
    }

    #[test]
    fn commit_error_downgrades_and_signals_fallback() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        bridge.fail_commit.store(true, Ordering::Release);

        assert!(ctrl.try_commit("润色后结果").is_err());
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert!(bridge.events().is_empty());
    }

    #[test]
    fn ime_disabled_keeps_track_b_with_zero_bridge_activity() {
        let bridge = MockBridge::new(false, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert_eq!(ctrl.try_commit("测试").unwrap(), false);
        assert!(bridge.events().is_empty());
    }

    #[test]
    fn multiline_final_text_falls_back_to_clipboard_with_zero_tsf_calls() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);

        assert_eq!(ctrl.try_commit("第一行\n第二行\n第三行").unwrap(), false);
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert!(bridge.events().is_empty());
    }
}
