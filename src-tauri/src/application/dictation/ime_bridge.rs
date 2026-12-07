//! 听写与内置输入法原生流式上屏的桥接与双轨自动降级控制器。
//!
//! - 轨道 A（`NativeIme`）：前台窗口处于已连接、非密码框的说吧输入法会话时，
//!   锁定该会话 ID，录音中节流推送原生下划线组合串预览，松手润色后直接原生 Commit 上屏，
//!   全程不读写剪贴板。
//! - 轨道 B（`Clipboard`）：不满足任一条件、或中途切换输入法/失焦/断连/失败时，
//!   仅向原绑定会话清理旧预览并无缝回退至原有 `inject_text_with_policy` 粘贴交付路径。

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ime::session::ImeCommitBridge;

/// 识别中间结果推送至 TSF 的最小节流间隔，避免高频刷新拖慢宿主编辑器重排。
const PREVIEW_THROTTLE: Duration = Duration::from_millis(40);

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
    last_pushed_text: String,
    last_push_at: Option<Instant>,
    has_pushed_preview: bool,
    min_push_interval: Duration,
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
            last_pushed_text: String::new(),
            last_push_at: None,
            has_pushed_preview: false,
            min_push_interval: PREVIEW_THROTTLE,
        }
    }

    pub(super) fn track(&self) -> DeliveryTrack {
        self.track
    }

    pub(super) fn is_native(&self) -> bool {
        self.track == DeliveryTrack::NativeIme && self.bound_session_id.is_some()
    }

    pub(super) fn bound_session_id(&self) -> Option<u64> {
        self.bound_session_id
    }

    pub(super) fn has_pushed_preview(&self) -> bool {
        self.has_pushed_preview
    }

    /// 宿主输入框失焦或切换输入焦点时，立刻清空原会话未定下划线预览并降级为轨道 B，
    /// 返回 `true` 表示发生了从轨道 A 到轨道 B 的切换（调用方应立刻把已识别文本切回悬浮胶囊）。
    pub(super) fn downgrade_on_focus_loss(&mut self) -> bool {
        if self.track != DeliveryTrack::NativeIme {
            return false;
        }
        self.downgrade_to_clipboard();
        true
    }

    /// 将实时识别的组合文本节流推送为原生下划线预览（多行中间态折叠为空格以适配 TSF 单行组合串）。
    /// 若中途原绑定会话断开、切换输入法或切入密码框，自动清理原会话预览并降级为轨道 B。
    pub(super) fn push_preview(&mut self, text: &str, now: Instant) -> bool {
        if self.track != DeliveryTrack::NativeIme {
            return false;
        }
        let Some(sid) = self.bound_session_id else {
            self.track = DeliveryTrack::Clipboard;
            return false;
        };
        let normalized = normalize_single_line_preview(text);
        if normalized == self.last_pushed_text {
            return true;
        }
        let edge_transition = self.last_pushed_text.is_empty() || normalized.is_empty();
        if !edge_transition {
            if let Some(prev) = self.last_push_at {
                if now.saturating_duration_since(prev) < self.min_push_interval {
                    return false;
                }
            }
        }
        if !self
            .bridge
            .is_ime_session_active_for_foreground(sid, self.target_hwnd)
        {
            self.downgrade_to_clipboard();
            return false;
        }
        match self.bridge.push_voice_composition(sid, &normalized, -1) {
            Ok(()) => {
                self.last_pushed_text.clear();
                self.last_pushed_text.push_str(&normalized);
                self.last_push_at = Some(now);
                self.has_pushed_preview = !normalized.is_empty();
                true
            }
            Err(_) => {
                self.downgrade_to_clipboard();
                false
            }
        }
    }

    /// 尝试经轨道 A 原生提交最终润色文本（不触碰剪贴板）。
    /// - 若最终文本包含换行（`\n`/`\r`），Chromium/Electron 等宿主的 TSF `SetText` 会截断首行之后的内容，
    ///   因此先清空未定下划线预览并降级返回 `Ok(false)`，交由轨道 B 剪贴板粘贴完整多行文本；
    /// - `Ok(true)`：已原生提交完成，调用方无需再走剪贴板粘贴；
    /// - `Ok(false)`：当前不在轨道 A、含换行需走剪贴板或原绑定会话已切换，调用方应无缝走轨道 B；
    /// - `Err(msg)`：原生提交失败（已自动清理并降级为轨道 B），调用方应记日志并立即降级走轨道 B。
    pub(super) fn try_commit(&mut self, final_text: &str) -> Result<bool, String> {
        if self.track != DeliveryTrack::NativeIme {
            return Ok(false);
        }
        let Some(sid) = self.bound_session_id else {
            self.track = DeliveryTrack::Clipboard;
            return Ok(false);
        };
        if final_text.is_empty() {
            self.cancel();
            return Ok(true);
        }
        if final_text.contains('\n') || final_text.contains('\r') {
            self.downgrade_to_clipboard();
            return Ok(false);
        }
        if !self
            .bridge
            .is_ime_session_active_for_foreground(sid, self.target_hwnd)
        {
            self.downgrade_to_clipboard();
            return Ok(false);
        }
        match self.bridge.commit_voice_text(sid, final_text) {
            Ok(()) => {
                self.has_pushed_preview = false;
                self.last_pushed_text.clear();
                self.last_push_at = None;
                Ok(true)
            }
            Err(err) => {
                self.downgrade_to_clipboard();
                Err(err)
            }
        }
    }

    /// 听写取消、报错、失败回退或转为助手展示时，仅向原绑定会话清空下划线预览。
    pub(super) fn cancel(&mut self) {
        if let Some(sid) = self.bound_session_id {
            if self.has_pushed_preview {
                let _ = self.bridge.cancel_voice_composition(sid);
            }
        }
        self.has_pushed_preview = false;
        self.last_pushed_text.clear();
        self.last_push_at = None;
    }

    fn downgrade_to_clipboard(&mut self) {
        if let Some(sid) = self.bound_session_id {
            if self.has_pushed_preview {
                let _ = self.bridge.cancel_voice_composition(sid);
            }
        }
        self.track = DeliveryTrack::Clipboard;
        self.has_pushed_preview = false;
        self.last_pushed_text.clear();
        self.last_push_at = None;
    }
}

fn normalize_single_line_preview(text: &str) -> String {
    if !text.contains('\n') && !text.contains('\r') {
        return text.to_string();
    }
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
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
            if !self.active.load(Ordering::Acquire)
                || self.focused_sid.load(Ordering::Acquire) != session_id
            {
                return Err("session mismatch".into());
            }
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
    fn track_a_streams_with_throttle_and_commits_natively() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        assert_eq!(ctrl.track(), DeliveryTrack::NativeIme);

        let t0 = Instant::now();
        assert!(ctrl.push_preview("你好", t0));
        assert!(!ctrl.push_preview("你好世", t0 + Duration::from_millis(10)));
        assert!(ctrl.push_preview("你好世界", t0 + Duration::from_millis(50)));
        assert_eq!(ctrl.try_commit("你好，世界！").unwrap(), true);

        assert_eq!(
            bridge.events(),
            vec![
                "sid1:comp:你好:-1",
                "sid1:comp:你好世界:-1",
                "sid1:commit:你好，世界！"
            ]
        );
    }

    #[test]
    fn cancel_clears_only_bound_session_even_after_focus_switches_to_new_session() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        let t0 = Instant::now();
        assert!(ctrl.push_preview("旧会话预览", t0));

        // 焦点已切至新会话 sid2，旧控制器 cancel 必须只发往 sid1，绝不触碰 sid2。
        bridge.focused_sid.store(2, Ordering::Release);
        ctrl.cancel();
        assert_eq!(bridge.events(), vec!["sid1:comp:旧会话预览:-1", "sid1:cancel"]);
    }

    #[test]
    fn mid_session_disconnect_downgrades_to_track_b_seamlessly() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        let t0 = Instant::now();
        assert!(ctrl.push_preview("说了一半", t0));

        bridge.active.store(false, Ordering::Release);
        assert!(!ctrl.push_preview("说了一半切窗了", t0 + Duration::from_millis(80)));
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert_eq!(ctrl.try_commit("完整文本").unwrap(), false);
        assert_eq!(bridge.events(), vec!["sid1:comp:说了一半:-1", "sid1:cancel"]);
    }

    #[test]
    fn commit_error_downgrades_and_signals_fallback() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        let t0 = Instant::now();
        assert!(ctrl.push_preview("待润色", t0));
        bridge.fail_commit.store(true, Ordering::Release);

        assert!(ctrl.try_commit("润色后结果").is_err());
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert_eq!(bridge.events(), vec!["sid1:comp:待润色:-1", "sid1:cancel"]);
    }

    #[test]
    fn ime_disabled_keeps_track_b_with_zero_bridge_activity() {
        let bridge = MockBridge::new(false, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert!(!ctrl.push_preview("测试", Instant::now()));
        assert_eq!(ctrl.try_commit("测试").unwrap(), false);
        ctrl.cancel();
        assert!(bridge.events().is_empty());
    }

    #[test]
    fn multiline_final_text_cancels_preview_and_falls_back_to_clipboard() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        let t0 = Instant::now();
        assert!(ctrl.push_preview("第一行\n第二行", t0));

        // 含换行的最终润色文本必须先清空未定组合串，再交由轨道 B 粘贴全部行。
        assert_eq!(ctrl.try_commit("第一行\n第二行\n第三行").unwrap(), false);
        assert_eq!(ctrl.track(), DeliveryTrack::Clipboard);
        assert_eq!(
            bridge.events(),
            vec!["sid1:comp:第一行 第二行:-1", "sid1:cancel"]
        );
    }

    #[test]
    fn focus_loss_clears_only_uncommitted_preview_and_switches_to_clipboard() {
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut ctrl = VoiceImeController::new(bridge.clone(), Some(1001), true);
        assert!(ctrl.push_preview("未定语音预览", Instant::now()));
        assert!(ctrl.is_native());

        assert!(ctrl.downgrade_on_focus_loss());
        assert!(!ctrl.is_native());
        assert!(!ctrl.downgrade_on_focus_loss());
        assert_eq!(
            bridge.events(),
            vec!["sid1:comp:未定语音预览:-1", "sid1:cancel"]
        );
    }
}
