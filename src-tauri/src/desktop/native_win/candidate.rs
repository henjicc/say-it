//! 原生输入法候选条的快照测试驱动；窗口声明在 `desktop/native_candidate.rs`。
pub(crate) mod snapshot_driver {
    use crate::desktop::native_candidate::CandidateWindow as Window;
    use crate::desktop::native_win::host;
    pub(crate) use sayit_overlay_core::ime_candidate::{
        AiHintState, CandidateBadge, CandidateCommand, CandidateItem, ImeCandidateViewModel,
    };
    use sayit_overlay_core::look::Look;
    use windows::Win32::Foundation::HWND;

    pub(crate) const FRAME_TIMER: usize = host::FRAME_TIMER;

    pub(crate) fn create_window() -> HWND {
        host::create_window::<Window>().expect("创建原生输入法候选条窗口失败")
    }

    pub(crate) fn apply(hwnd: HWND, command: CandidateCommand) {
        host::apply::<Window>(hwnd, command);
    }

    pub(crate) fn set_look(hwnd: HWND, look: Look) {
        host::set_window_look::<Window>(hwnd, look);
    }

    pub(crate) fn frame_timer_active(hwnd: HWND) -> bool {
        host::frame_timer_active::<Window>(hwnd)
    }

    pub(crate) fn capture(hwnd: HWND) -> Option<crate::desktop::native_win::test_seams::Capture> {
        host::capture::<Window>(hwnd)
    }
}
