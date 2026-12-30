//! Windows 原生输入法候选条控制器：复用共享高优先级 UI 线程与 Direct2D 渲染（绝不抢焦点），
//! 按听写会话 `epoch` 与原生语音指示器互斥协调，并通过独立后台线程回传鼠标点选/翻页动作。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use sayit_overlay_core::canvas::TextEngine;
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::ime_candidate::{
    AiHintState, CandidateAction, CandidateCommand, ImeCandidate,
};
use sayit_overlay_core::look::Look;
use sayit_overlay_core::spec::{OverlaySpec, Placement};
use sayit_sdk_host::ime_host::{CandidateResponse, InputRect};

use crate::overlay_host::{monitor_metrics_at, post, post_if_started, set_look};

type ActionHandler = Arc<dyn Fn(CandidateAction) + Send + Sync>;

static VISIBLE: AtomicBool = AtomicBool::new(false);
/// 当前持有候选条抑制权的听写会话 epoch（0 表示未抑制）；仅持有同一 epoch 的结束调用可解除抑制。
static ACTIVE_VOICE_EPOCH: AtomicU64 = AtomicU64::new(0);
static ACTION_HANDLER: OnceLock<Mutex<Option<ActionHandler>>> = OnceLock::new();
static ACTION_DISPATCH_TX: OnceLock<mpsc::Sender<CandidateAction>> = OnceLock::new();

fn action_handler_slot() -> &'static Mutex<Option<ActionHandler>> {
    ACTION_HANDLER.get_or_init(|| Mutex::new(None))
}

fn action_dispatch_tx() -> &'static mpsc::Sender<CandidateAction> {
    ACTION_DISPATCH_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<CandidateAction>();
        let _ = std::thread::Builder::new()
            .name("sayit-ime-candidate-actions".to_string())
            .spawn(move || {
                while let Ok(action) = rx.recv() {
                    let handler = action_handler_slot()
                        .lock()
                        .ok()
                        .and_then(|g| g.clone());
                    if let Some(cb) = handler {
                        cb(action);
                    }
                }
            });
        tx
    })
}

pub(crate) fn set_action_handler(handler: Option<ActionHandler>) {
    if let Ok(mut guard) = action_handler_slot().lock() {
        *guard = handler;
    }
}

/// 候选条启动或外观变更时同步共享悬浮窗主题外观，避免按键热路径广播全悬浮窗重绘。
pub(crate) fn sync_look(look: Look) {
    set_look(look);
}

pub(crate) struct CandidateWindow;

impl OverlaySpec for CandidateWindow {
    const NAME: &'static str = "sayit-native-ime-candidate";
    const TITLE: &'static str = "说吧!输入法候选条";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    /// `FOCUSABLE = false` 确保窗口带 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`
    /// 且拦截 `WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`，点击选词/翻页绝不抢目标软件焦点。
    const FOCUSABLE: bool = false;
    type Command = CandidateCommand;
    type Action = CandidateAction;
    type Model<T: TextEngine + 'static> = ImeCandidate;

    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> ImeCandidate {
        ImeCandidate::new(dpi, look)
    }

    fn dispatch(action: CandidateAction) {
        // 严禁在共享高优先级 Win32 UI 线程上同步等待 SessionManager/MsimeEngine 锁：
        // 立即投递至独立后台线程按序执行。
        let _ = action_dispatch_tx().send(action);
    }
}

/// 语音听写启动时登记当前会话 `epoch` 并隐藏候选条，避免与听写悬浮指示器重叠。
pub(crate) fn begin_voice_dictation_suppression(epoch: u64) {
    ACTIVE_VOICE_EPOCH.store(epoch.max(1), Ordering::Release);
    hide_candidate_bar();
}

/// 仅当当前抑制权仍属于 `epoch` 时解除抑制，防止过期听写的收尾误关新一轮听写的互斥态。
pub(crate) fn end_voice_dictation_suppression(epoch: u64) {
    let token = epoch.max(1);
    let _ = ACTIVE_VOICE_EPOCH.compare_exchange(token, 0, Ordering::AcqRel, Ordering::Acquire);
}

pub(crate) fn is_voice_suppressing() -> bool {
    ACTIVE_VOICE_EPOCH.load(Ordering::Acquire) != 0
}

pub(crate) fn hide_candidate_bar() {
    if VISIBLE.swap(false, Ordering::AcqRel) {
        post_if_started::<CandidateWindow>(CandidateCommand::Hide);
    }
}

fn input_rect_to_px(rect: InputRect) -> PxRect {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    PxRect::new(rect.left, rect.top, w, h)
}

fn monitor_work_and_dpi_for_caret(caret: PxRect) -> (PxRect, Option<u32>) {
    let (work, _monitor, dpi) = monitor_metrics_at(caret.x, caret.bottom());
    (work, (dpi >= 96).then_some(dpi))
}

/// 根据会话最新候选快照、AI 辅助提示（灰字续写 / 纠错态）与光标位置显示/更新/隐藏原生候选条。
pub(crate) fn sync_candidate_bar(
    response: &CandidateResponse,
    caret: Option<InputRect>,
    ai_hint: AiHintState,
) {
    let has_ai_hint = ai_hint != AiHintState::None;
    let has_composition =
        response.composing && (!response.preedit.is_empty() || !response.candidates.is_empty());
    if is_voice_suppressing() || (!has_composition && !has_ai_hint) {
        hide_candidate_bar();
        return;
    }
    let view = response.to_view_model(ai_hint);
    let caret_px = caret.map(input_rect_to_px);
    let was_visible = VISIBLE.swap(true, Ordering::AcqRel);
    match (was_visible, caret_px) {
        (false, Some(c)) => {
            let (work, monitor_dpi) = monitor_work_and_dpi_for_caret(c);
            post::<CandidateWindow>(CandidateCommand::Show {
                view,
                caret: c,
                work,
                monitor_dpi,
            });
        }
        (false, None) => {
            let fallback_caret = PxRect::new(200, 200, 2, 22);
            let (work, monitor_dpi) = monitor_work_and_dpi_for_caret(fallback_caret);
            post::<CandidateWindow>(CandidateCommand::Show {
                view,
                caret: fallback_caret,
                work,
                monitor_dpi,
            });
        }
        (true, Some(c)) => {
            let (work, monitor_dpi) = monitor_work_and_dpi_for_caret(c);
            post::<CandidateWindow>(CandidateCommand::Update {
                view,
                caret: Some(c),
                work: Some(work),
                monitor_dpi,
            });
        }
        (true, None) => {
            post::<CandidateWindow>(CandidateCommand::Update {
                view,
                caret: None,
                work: None,
                monitor_dpi: None,
            });
        }
    }
}

/// 仅更新光标位置（例如 TSF 上报 `update_input_pos`）。
pub(crate) fn move_candidate_bar_caret(caret: InputRect) {
    if !VISIBLE.load(Ordering::Acquire) || is_voice_suppressing() {
        return;
    }
    let caret_px = input_rect_to_px(caret);
    let (work, monitor_dpi) = monitor_work_and_dpi_for_caret(caret_px);
    post_if_started::<CandidateWindow>(CandidateCommand::MoveCaret {
        caret: caret_px,
        work,
        monitor_dpi,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayit_overlay_core::ime_candidate::CandidateBadge;
    use sayit_sdk_host::ime_host::{CandidatePayload, CandidateSource};

    #[test]
    fn candidate_response_to_view_model_maps_badges_and_pagination() {
        let resp = CandidateResponse {
            preedit: "shuo ba".into(),
            cursor: 7,
            composing: true,
            ascii_mode: false,
            full_shape: false,
            schema_id: "rime_ice".into(),
            schema_name: "水杉全拼".into(),
            candidates: vec![
                CandidatePayload {
                    text: "说吧".into(),
                    comment: "屏幕".into(),
                    label: "1".into(),
                    source: CandidateSource::ScreenHotword,
                },
                CandidatePayload {
                    text: "说话".into(),
                    comment: String::new(),
                    label: String::new(),
                    source: CandidateSource::AiReranked,
                },
            ],
            highlighted: 0,
            page: 1,
            is_last_page: false,
        };
        let vm = resp.to_view_model(AiHintState::None);
        assert_eq!(vm.preedit, "shuo ba");
        assert!(vm.has_prev_page);
        assert!(vm.has_next_page);
        assert_eq!(vm.candidates[0].badge, CandidateBadge::ScreenHotword);
        assert_eq!(vm.candidates[1].label, "2");
        assert_eq!(vm.candidates[1].badge, CandidateBadge::AiReranked);

        let ghost_vm = CandidateResponse::default().to_view_model(AiHintState::CompletionPreview {
            ghost_text: "一起讨论一下".into(),
        });
        assert!(!ghost_vm.is_empty());
    }

    #[test]
    fn stale_epoch_end_does_not_clear_newer_voice_suppression() {
        // 0 规范化为 1，确保不会与未抑制态（0）冲突。
        begin_voice_dictation_suppression(0);
        assert!(is_voice_suppressing());
        end_voice_dictation_suppression(0);
        assert!(!is_voice_suppressing());

        begin_voice_dictation_suppression(10);
        assert!(is_voice_suppressing());
        begin_voice_dictation_suppression(11);
        assert!(is_voice_suppressing());

        // 过期会话 epoch=10 收尾不得清除新会话 epoch=11 的互斥抑制态。
        end_voice_dictation_suppression(10);
        assert!(is_voice_suppressing());

        // 只有当前会话 epoch=11 结束时才解除抑制。
        end_voice_dictation_suppression(11);
        assert!(!is_voice_suppressing());
    }

    #[test]
    fn candidate_dispatch_runs_off_caller_thread() {
        let caller_tid = std::thread::current().id();
        let (tx, rx) = mpsc::channel();
        set_action_handler(Some(Arc::new(move |action| {
            let _ = tx.send((std::thread::current().id(), action));
        })));
        <CandidateWindow as OverlaySpec>::dispatch(CandidateAction::SelectCandidate(2));
        let (worker_tid, action) = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("后台动作线程应收到候选条动作");
        set_action_handler(None);
        assert_ne!(worker_tid, caller_tid);
        assert_eq!(action, CandidateAction::SelectCandidate(2));
    }
}
