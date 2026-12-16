//! 智能助手回答窗的原生实现：窗口声明、对外命令与动作派发。
//!
//! 模型在 overlay-core 的 `answer`；回答内容、置顶和会话都由 `application::assistant` 保存，
//! 这里只把快照投给窗口，把窗口里的操作转回那边的命令。

use super::native_common::{post, post_if_started, run_action};
use sayit_overlay_core::answer::{
    Answer, AnswerAction, AnswerView, CapsuleAnchor, CapsulePhase, Command, HistoryItem, MotionKind,
};
use sayit_overlay_core::assistant_dock::{
    compute_dock_bounds, dock_pill_screen_rect, predict_dock_pill_screen_rect,
    snap_dock_to_nearest_edge, AssistantDock, DockAction, DockBubble, DockCommand, DockEdge,
};
use sayit_overlay_core::canvas::TextEngine;
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::Look;
use sayit_overlay_core::spec::{OverlaySpec, Placement};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();
static VISIBLE: AtomicBool = AtomicBool::new(false);
static CAPSULE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 本次胶囊是否已由停靠栏 `+` 按钮提前原位变身启动；为 true 时开麦后不再重置胶囊位置。
static CAPSULE_FROM_DOCK_ADD: AtomicBool = AtomicBool::new(false);
static FOCUSED: AtomicBool = AtomicBool::new(false);
static DOCK_VISIBLE: AtomicBool = AtomicBool::new(false);
static DOCK_WORK: Mutex<Option<PxRect>> = Mutex::new(None);
static DOCK_BOUNDS: Mutex<Option<PxRect>> = Mutex::new(None);
/// 用户手动拖动停靠栏后的坐标（DesktopPx）；停靠栏临时隐藏时也不清空，与 `AssistantDock::custom_pos` 保持一致。
static DOCK_CUSTOM_POS: Mutex<Option<(i32, i32)>> = Mutex::new(None);
/// 停靠栏当前吸附的工作区边（左/右/上/下），用于新增/折叠气泡时的精确位置预测。
static DOCK_EDGE: Mutex<DockEdge> = Mutex::new(DockEdge::Right);
/// 最近一次展开卡片或思考胶囊的视觉屏幕位置、所在屏工作区及是否由用户手动拖动，
/// 用于停靠栏首次折叠时就近吸附到用户当前放置的屏幕边而非固定跑向右边。
static LAST_ANSWER_ANCHOR: Mutex<Option<(PxRect, PxRect, bool)>> = Mutex::new(None);
/// 首次折叠按回答窗/胶囊位置计算出的初始停靠锚点，随下一次 `native_assistant_dock_sync` 下发给停靠栏。
static DOCK_PENDING_ANCHOR: Mutex<Option<((i32, i32), DockEdge, PxRect)>> = Mutex::new(None);
/// 当前回答能否继续追问（问答类回答才有对话上下文）。
static CAN_FOLLOW_UP: AtomicBool = AtomicBool::new(false);
/// 当前语音追问是不是按住听写快捷键开始的（决定语音条提示「松开发送」还是「点这里发送」）。
static HOTKEY_VOICE: AtomicBool = AtomicBool::new(false);

pub(crate) struct AnswerWindow;
impl OverlaySpec for AnswerWindow {
    const NAME: &'static str = "sayit-native-answer";
    const TITLE: &'static str = "说吧!智能助手";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = true;
    const GPU_COMPOSITION: bool = true;
    type Command = Command;
    type Action = AnswerAction;
    type Model<T: TextEngine + 'static> = Answer<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Answer<T::Layout> {
        Answer::new(dpi, look)
    }
    fn dispatch(action: AnswerAction) {
        if super::native_test::testing(super::native_test::TestWindow::Answer) {
            // 测试中只响应关闭，其余操作都不触发真实请求。
            if action == AnswerAction::Close {
                super::native_test::closed_by_button(super::native_test::TestWindow::Answer);
            }
            return;
        }
        run_action(move || run(action));
    }
}

pub(crate) struct AssistantDockWindow;
impl OverlaySpec for AssistantDockWindow {
    const NAME: &'static str = "sayit-native-assistant-dock";
    const TITLE: &'static str = "说吧!智能助手气泡";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = false;
    type Command = DockCommand;
    type Action = DockAction;
    type Model<T: TextEngine + 'static> = AssistantDock<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> AssistantDock<T::Layout> {
        AssistantDock::new(dpi, look)
    }
    fn dispatch(action: DockAction) {
        run_action(move || run_dock(action));
    }
}

/// SAYIT_NATIVE_ASSISTANT=0 时回退到 WebView 回答窗；进程内只读一次。
pub(crate) fn native_answer_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| super::native_common::native_window_enabled("SAYIT_NATIVE_ASSISTANT"))
}

pub(crate) fn native_answer_visible() -> bool {
    VISIBLE.load(Ordering::Acquire)
}

pub(crate) fn native_answer_capsule_active() -> bool {
    CAPSULE_ACTIVE.load(Ordering::Acquire)
}

/// 回答窗拿着键盘焦点时，听写快捷键用于语音追问。
pub(crate) fn hotkey_follows_up() -> bool {
    native_answer_enabled()
        && native_answer_visible()
        && !native_answer_capsule_active()
        && FOCUSED.load(Ordering::Acquire)
        && CAN_FOLLOW_UP.load(Ordering::Acquire)
}

fn monitor_work_and_scale(app: &AppHandle, point: (i32, i32)) -> (PxRect, f64) {
    app.monitor_from_point(f64::from(point.0), f64::from(point.1))
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
        .map(|monitor| {
            let area = monitor.work_area();
            let scale = monitor.scale_factor().max(1.0);
            (
                PxRect::new(
                    area.position.x,
                    area.position.y,
                    area.size.width as i32,
                    area.size.height as i32,
                ),
                scale,
            )
        })
        .unwrap_or((PxRect::default(), 1.0))
}

fn dock_motion_for_work(work: PxRect, scale: f64) -> MotionKind {
    match DOCK_EDGE.lock().ok().map(|g| *g).unwrap_or(DockEdge::Right) {
        DockEdge::Left => return MotionKind::LeftDock,
        DockEdge::Right => return MotionKind::RightDock,
        DockEdge::Top | DockEdge::Bottom => {}
    }
    let half_dock_w =
        (f64::from(sayit_overlay_core::assistant_dock::DOCK_DIP_WIDTH) * 0.5 * scale.max(1.0))
            .round() as i32;
    let center_x = DOCK_CUSTOM_POS
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|(x, _)| x + half_dock_w)
        .or_else(|| {
            DOCK_BOUNDS
                .lock()
                .ok()
                .and_then(|g| *g)
                .map(|dock| dock.x + dock.width / 2)
        });
    if let Some(cx) = center_x {
        if work.width > 0 && cx < work.x + work.width / 2 {
            return MotionKind::LeftDock;
        }
    }
    MotionKind::RightDock
}

fn show_answer_inner(
    app: &AppHandle,
    view: AnswerView,
    focus: bool,
    motion: MotionKind,
    dock_rect: Option<PxRect>,
    remaining_docked: usize,
    open_history: bool,
    from_dock: bool,
) {
    let cursor = app
        .cursor_position()
        .map(|point| (point.x.round() as i32, point.y.round() as i32))
        .unwrap_or_default();
    let (work, scale) = if from_dock {
        let dock_center = dock_rect
            .or_else(|| DOCK_BOUNDS.lock().ok().and_then(|g| *g))
            .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
            .unwrap_or(cursor);
        monitor_work_and_scale(app, dock_center)
    } else {
        monitor_work_and_scale(app, cursor)
    };
    let card_w = (520.0 * scale).round() as i32;
    let gap = (10.0 * scale).round() as i32;
    let edge = (12.0 * scale).round() as i32;
    let pointer = if from_dock {
        if let Some(pill) = dock_rect {
            if remaining_docked == 0 {
                // 仅此 1 条气泡：直接以气泡就近边缘为锚点原地舒展，几乎零位移。
                let pill_cx = pill.x + pill.width / 2;
                let work_cx = work.x + work.width / 2;
                let x = if work.width > 0 && pill_cx >= work_cx {
                    pill.right() - card_w
                } else {
                    pill.x
                };
                (x, pill.y)
            } else {
                // 仍有其他挂起气泡：紧贴气泡栈空间更充裕的一侧展开（10px 间距），其余气泡保持可见可点。
                let space_left = pill.x - work.x;
                let space_right = work.right() - pill.right();
                let x = if work.width > 0
                    && (space_right >= card_w + gap + edge || space_right > space_left)
                {
                    pill.right() + gap
                } else {
                    pill.x - card_w - gap
                };
                (x, pill.y)
            }
        } else if let Some(dock) = DOCK_BOUNDS.lock().ok().and_then(|g| *g) {
            let x = match motion {
                MotionKind::LeftDock => dock.x + dock.width + gap,
                MotionKind::RightDock | MotionKind::Appear => dock.x - card_w - gap,
            };
            (x, dock.y)
        } else {
            cursor
        }
    } else if open_history && work.width > 0 && work.height > 0 {
        let x = work.x + (work.width - card_w) / 2;
        let y = work.y + (work.height as f64 * 0.18).round() as i32;
        (x, y)
    } else {
        cursor
    };

    let _ = APP.set(app.clone());
    super::native_common::native_overlay_start();
    super::native_common::native_overlay_set_look(super::floating_orb::native_look(app));
    VISIBLE.store(true, Ordering::Release);
    CAPSULE_ACTIVE.store(false, Ordering::Release);
    CAPSULE_FROM_DOCK_ADD.store(false, Ordering::Release);
    native_assistant_dock_set_add_hidden(false);
    CAN_FOLLOW_UP.store(view.can_follow_up, Ordering::Release);
    if from_dock {
        if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
            *anchor = None;
        }
    } else {
        let initial_rect = PxRect::new(pointer.0, pointer.1, card_w, (240.0 * scale).round() as i32);
        if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
            *anchor = Some((initial_rect, work, false));
        }
    }
    post::<AnswerWindow>(Command::Show {
        view,
        pointer,
        work,
        focus,
        motion,
        dock_rect,
        open_history,
    });
}

/// 在鼠标位置附近弹出智能助手紧凑胶囊（聆听 / 思考），不抢焦点；
/// 随后收到 `native_answer_show` 时将在原地丝滑形变为完整卡片。
pub(crate) fn native_answer_show_capsule(app: &AppHandle, phase: CapsulePhase, text: &str) {
    if !native_answer_enabled() {
        return;
    }
    if CAPSULE_FROM_DOCK_ADD.swap(false, Ordering::AcqRel) && CAPSULE_ACTIVE.load(Ordering::Acquire)
    {
        return;
    }
    let cursor = app
        .cursor_position()
        .map(|point| (point.x.round() as i32, point.y.round() as i32))
        .unwrap_or_default();
    let (work, scale) = monitor_work_and_scale(app, cursor);
    let _ = APP.set(app.clone());
    super::native_common::native_overlay_start();
    super::native_common::native_overlay_set_look(super::floating_orb::native_look(app));
    VISIBLE.store(true, Ordering::Release);
    CAPSULE_ACTIVE.store(true, Ordering::Release);
    FOCUSED.store(false, Ordering::Release);
    CAN_FOLLOW_UP.store(false, Ordering::Release);
    if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
        let pill_w = (f64::from(sayit_overlay_core::assistant_dock::PILL_WIDTH) * scale).round() as i32;
        let pill_h = (38.0 * scale).round() as i32;
        *anchor = Some((PxRect::new(cursor.0, cursor.1, pill_w, pill_h), work, false));
    }
    post::<AnswerWindow>(Command::ShowCapsule {
        phase,
        text: text.to_owned(),
        pointer: cursor,
        work,
        anchor: CapsuleAnchor::CursorLeft,
    });
}

/// 从停靠栏 `+` 按钮原位变身为语音悬浮球（`34×34 → 52×52`），按停靠侧智能选择向左/向右延展方向。
pub(crate) fn native_answer_show_capsule_from_dock_add(
    app: &AppHandle,
    add_rect: PxRect,
    grow_left: bool,
) {
    if !native_answer_enabled() {
        return;
    }
    let center = (add_rect.x + add_rect.width / 2, add_rect.y + add_rect.height / 2);
    let (detected_work, _) = monitor_work_and_scale(app, center);
    let work = DOCK_WORK
        .lock()
        .ok()
        .and_then(|g| *g)
        .filter(|w| w.width > 0 && w.height > 0)
        .unwrap_or(detected_work);
    let _ = APP.set(app.clone());
    super::native_common::native_overlay_start();
    super::native_common::native_overlay_set_look(super::floating_orb::native_look(app));
    VISIBLE.store(true, Ordering::Release);
    CAPSULE_ACTIVE.store(true, Ordering::Release);
    CAPSULE_FROM_DOCK_ADD.store(true, Ordering::Release);
    FOCUSED.store(false, Ordering::Release);
    CAN_FOLLOW_UP.store(false, Ordering::Release);
    if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
        *anchor = None;
    }
    post::<AnswerWindow>(Command::ShowCapsule {
        phase: CapsulePhase::Listening,
        text: String::new(),
        pointer: center,
        work,
        anchor: CapsuleAnchor::DockAdd {
            add_rect,
            grow_left,
        },
    });
}

pub(crate) fn native_assistant_dock_set_add_hidden(hidden: bool) {
    if !native_answer_enabled() {
        return;
    }
    post_if_started::<AssistantDockWindow>(DockCommand::SetAddHidden(hidden));
}

pub(crate) fn native_answer_update_capsule(phase: CapsulePhase, text: &str) {
    if !CAPSULE_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    post_if_started::<AnswerWindow>(Command::UpdateCapsule {
        phase,
        text: text.to_owned(),
    });
}

pub(crate) fn native_answer_hide_capsule_if_active() {
    if CAPSULE_ACTIVE.swap(false, Ordering::AcqRel) {
        native_answer_hide();
    }
}

/// 显示新回答：左上角对齐此刻的鼠标位置，放不下时由模型在鼠标所在屏的工作区里挪开。
pub(crate) fn native_answer_show(app: &AppHandle, view: AnswerView, focus: bool) {
    show_answer_inner(app, view, focus, MotionKind::Appear, None, 0, false, false);
}

/// 从挂起气泡展开回答：从来源气泡的精确屏幕矩形物理舒展成完整卡片。
pub(crate) fn native_answer_show_from_dock(
    app: &AppHandle,
    view: AnswerView,
    focus: bool,
    dock_rect: Option<PxRect>,
    remaining_docked: usize,
) {
    let anchor = dock_rect
        .or_else(|| DOCK_BOUNDS.lock().ok().and_then(|g| *g))
        .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
        .or_else(|| DOCK_CUSTOM_POS.lock().ok().and_then(|g| *g))
        .unwrap_or_default();
    let (detected_work, scale) = monitor_work_and_scale(app, anchor);
    let work = DOCK_WORK
        .lock()
        .ok()
        .and_then(|g| *g)
        .filter(|w| w.width > 0 && w.height > 0)
        .unwrap_or(detected_work);
    let motion = dock_motion_for_work(work, scale);
    show_answer_inner(
        app,
        view,
        focus,
        motion,
        dock_rect,
        remaining_docked,
        false,
        true,
    );
}

/// 直接以「历史记录」视图打开智能助手弹窗。
pub(crate) fn native_answer_show_history(
    app: &AppHandle,
    view: AnswerView,
    items: Vec<HistoryItem>,
) {
    show_answer_inner(app, view, true, MotionKind::Appear, None, 0, true, false);
    post_if_started::<AnswerWindow>(Command::SetHistory(items));
}

pub(crate) fn native_answer_set_history(items: Vec<HistoryItem>) {
    post_if_started::<AnswerWindow>(Command::SetHistory(items));
}

pub(crate) fn native_answer_update(view: AnswerView) {
    CAN_FOLLOW_UP.store(view.can_follow_up, Ordering::Release);
    post_if_started::<AnswerWindow>(Command::Update(view));
}

pub(crate) fn native_answer_voice(active: bool, text: &str, hotkey: Option<bool>) {
    if let Some(hotkey) = hotkey {
        HOTKEY_VOICE.store(hotkey, Ordering::Release);
    }
    post_if_started::<AnswerWindow>(Command::Voice {
        active,
        text: text.to_owned(),
        hotkey: HOTKEY_VOICE.load(Ordering::Acquire),
    });
}

pub(crate) fn native_answer_level(level: f32) {
    post_if_started::<AnswerWindow>(Command::Level(level));
}

pub(crate) fn native_answer_hide() {
    VISIBLE.store(false, Ordering::Release);
    CAPSULE_ACTIVE.store(false, Ordering::Release);
    CAPSULE_FROM_DOCK_ADD.store(false, Ordering::Release);
    FOCUSED.store(false, Ordering::Release);
    native_assistant_dock_set_add_hidden(false);
    post_if_started::<AnswerWindow>(Command::Hide(MotionKind::Appear));
}

/// 计算当前已展开停靠栏中第 `slot` 条气泡的实时屏幕矩形（DesktopPx），用于点击展开时的 1:1 像素起点。
pub(crate) fn current_dock_slot_screen_rect(
    app: &AppHandle,
    bubble_count: usize,
    slot: usize,
) -> Option<PxRect> {
    if bubble_count == 0 {
        return None;
    }
    let dock_bounds = DOCK_BOUNDS.lock().ok().and_then(|g| *g);
    let custom_pos = DOCK_CUSTOM_POS.lock().ok().and_then(|g| *g);
    let dock_edge = DOCK_EDGE.lock().ok().map(|g| *g).unwrap_or(DockEdge::Right);
    let anchor = dock_bounds
        .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
        .or(custom_pos)
        .unwrap_or_else(|| {
            app.cursor_position()
                .map(|p| (p.x.round() as i32, p.y.round() as i32))
                .unwrap_or_default()
        });
    let (work, scale) = monitor_work_and_scale(app, anchor);
    let rect = if let Some(bounds) = dock_bounds {
        dock_pill_screen_rect(bounds, slot, scale)
    } else {
        predict_dock_pill_screen_rect(custom_pos, dock_edge, work, bubble_count, slot, scale)
    };
    Some(rect)
}

/// 在停靠栏即将由隐藏态显现时，若尚未建立停靠位置或用户刚手动拖走过胶囊/回答窗，
/// 按最近一次胶囊/回答窗的视觉位置就近吸附到工作区四边之一，并排入 `SetAnchor` 下发给停靠栏。
fn seed_dock_anchor_from_last_answer(app: &AppHandle, bubble_count: usize) {
    let custom_pos = DOCK_CUSTOM_POS.lock().ok().and_then(|g| *g);
    let last_answer = LAST_ANSWER_ANCHOR.lock().ok().and_then(|g| *g);
    let Some((visual_rect, answer_work, user_dragged)) = last_answer else {
        return;
    };
    if custom_pos.is_some() && !user_dragged {
        return;
    }
    let center = (
        visual_rect.x + visual_rect.width / 2,
        visual_rect.y + visual_rect.height / 2,
    );
    let (detected_work, scale) = monitor_work_and_scale(app, center);
    let work = if answer_work.width > 0 && answer_work.height > 0 {
        answer_work
    } else {
        detected_work
    };
    let template = compute_dock_bounds(None, DockEdge::Right, work, bubble_count.max(1), scale);
    let candidate = PxRect::new(
        visual_rect.x + (visual_rect.width - template.width) / 2,
        visual_rect.y + (visual_rect.height - template.height) / 2,
        template.width,
        template.height,
    );
    let (snapped, edge) = snap_dock_to_nearest_edge(candidate, work, scale);
    let pos = (snapped.x, snapped.y);
    if let Ok(mut slot_pos) = DOCK_CUSTOM_POS.lock() {
        *slot_pos = Some(pos);
    }
    if let Ok(mut slot_edge) = DOCK_EDGE.lock() {
        *slot_edge = edge;
    }
    if let Ok(mut slot_work) = DOCK_WORK.lock() {
        *slot_work = Some(work);
    }
    if let Ok(mut pending) = DOCK_PENDING_ANCHOR.lock() {
        *pending = Some((pos, edge, work));
    }
    if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
        *anchor = Some((visual_rect, work, false));
    }
}

/// 预测挂起新会话后停靠栏中第 `slot` 条气泡的精确落点（DesktopPx）：
/// - 若停靠栏当前已有气泡在屏，遵循现有停靠位置；
/// - 若停靠栏为空且尚未固定过位置（或用户刚把胶囊/卡片拖到了别处），按当前胶囊/卡片所在位置就近吸附到四边之一。
pub(crate) fn predict_fold_target_rect(
    app: &AppHandle,
    new_count: usize,
    slot: usize,
) -> (PxRect, MotionKind) {
    if !DOCK_VISIBLE.load(Ordering::Acquire) {
        seed_dock_anchor_from_last_answer(app, new_count);
    }
    let custom_pos = DOCK_CUSTOM_POS.lock().ok().and_then(|g| *g);
    let dock_edge = DOCK_EDGE.lock().ok().map(|g| *g).unwrap_or(DockEdge::Right);
    let prev_bounds = DOCK_BOUNDS.lock().ok().and_then(|g| *g);
    let anchor = custom_pos
        .or_else(|| prev_bounds.map(|r| (r.x + r.width / 2, r.y + r.height / 2)))
        .unwrap_or_else(|| {
            app.cursor_position()
                .map(|p| (p.x.round() as i32, p.y.round() as i32))
                .unwrap_or_default()
        });
    let (detected_work, scale) = monitor_work_and_scale(app, anchor);
    let work = DOCK_WORK
        .lock()
        .ok()
        .and_then(|g| *g)
        .filter(|w| w.width > 0 && w.height > 0)
        .unwrap_or(detected_work);
    let motion = dock_motion_for_work(work, scale);
    let rect = predict_dock_pill_screen_rect(custom_pos, dock_edge, work, new_count, slot, scale);
    (rect, motion)
}

/// 挂起折叠：物理形变并飞向目标气泡的精确屏幕矩形，落位后由 `FoldLanded` 通知停靠栏瞬间显形。
pub(crate) fn native_answer_fold_to(target: PxRect, motion: MotionKind) {
    VISIBLE.store(false, Ordering::Release);
    CAPSULE_ACTIVE.store(false, Ordering::Release);
    CAPSULE_FROM_DOCK_ADD.store(false, Ordering::Release);
    FOCUSED.store(false, Ordering::Release);
    native_assistant_dock_set_add_hidden(false);
    post_if_started::<AnswerWindow>(Command::FoldTo { target, motion });
}

fn current_work_area(app: &AppHandle) -> PxRect {
    let anchor = DOCK_CUSTOM_POS
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_else(|| {
            app.cursor_position()
                .map(|point| (point.x.round() as i32, point.y.round() as i32))
                .unwrap_or_default()
        });
    monitor_work_and_scale(app, anchor).0
}

pub(crate) fn native_assistant_dock_sync(
    app: &AppHandle,
    bubbles: Vec<DockBubble>,
    instant_hide: bool,
) {
    if !native_answer_enabled() {
        return;
    }
    if bubbles.is_empty() {
        DOCK_VISIBLE.store(false, Ordering::Release);
        if let Ok(mut guard) = DOCK_WORK.lock() {
            *guard = None;
        }
        let cmd = if instant_hide {
            DockCommand::HideImmediate
        } else {
            DockCommand::Hide
        };
        post_if_started::<AssistantDockWindow>(cmd);
        return;
    }
    let _ = APP.set(app.clone());
    let was_visible = DOCK_VISIBLE.swap(true, Ordering::AcqRel);
    if !was_visible {
        seed_dock_anchor_from_last_answer(app, bubbles.len());
        super::native_common::native_overlay_start();
        super::native_common::native_overlay_set_look(super::floating_orb::native_look(app));
    }
    // 停靠栏首次出现时优先以用户拖动过的自定义位置所在屏为准，避免跨屏跳动。
    let work = {
        if let Ok(mut slot) = DOCK_WORK.lock() {
            if !was_visible || slot.is_none() {
                *slot = Some(current_work_area(app));
            }
            slot.unwrap_or_default()
        } else {
            current_work_area(app)
        }
    };
    if let Some((custom_pos, edge, seed_work)) =
        DOCK_PENDING_ANCHOR.lock().ok().and_then(|mut g| g.take())
    {
        post::<AssistantDockWindow>(DockCommand::SetAnchor {
            custom_pos,
            edge,
            work: seed_work,
        });
    }
    post::<AssistantDockWindow>(DockCommand::Sync { bubbles, work });
}

#[allow(dead_code)]
pub(crate) fn native_assistant_dock_hide() {
    DOCK_VISIBLE.store(false, Ordering::Release);
    if let Ok(mut guard) = DOCK_WORK.lock() {
        *guard = None;
    }
    post_if_started::<AssistantDockWindow>(DockCommand::Hide);
}

/// 追问快捷键的显示名，与设置页的写法一致。
pub(crate) fn hotkey_label(
    key_code: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    caps_lock: bool,
) -> Option<String> {
    let key_code = key_code.trim();
    if key_code.is_empty() {
        return None;
    }
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<String> = Vec::new();
    if caps_lock {
        parts.push("Caps Lock".into());
    }
    for (held, windows, macos) in [
        (ctrl, "Ctrl", "⌃"),
        (alt, "Alt", "⌥"),
        (shift, "Shift", "⇧"),
        (meta, "Win", "⌘"),
    ] {
        if held {
            parts.push(if mac { macos } else { windows }.into());
        }
    }
    let side = |code: &str| {
        let left = crate::i18n::tr3("左", "左", "Left");
        let right = crate::i18n::tr3("右", "右", "Right");
        let (name, side) = match code {
            "ControlLeft" => ("Ctrl", left),
            "ControlRight" => ("Ctrl", right),
            "AltLeft" => (if mac { "Option" } else { "Alt" }, left),
            "AltRight" => (if mac { "Option" } else { "Alt" }, right),
            "ShiftLeft" => ("Shift", left),
            "ShiftRight" => ("Shift", right),
            "MetaLeft" => (if mac { "Command" } else { "Win" }, left),
            "MetaRight" => (if mac { "Command" } else { "Win" }, right),
            _ => return None,
        };
        Some(format!("{side} {name}"))
    };
    let key = side(key_code).unwrap_or_else(|| match key_code {
        "CapsLock" => "Caps Lock".into(),
        "Space" => "Space".into(),
        "MouseMiddle" => crate::i18n::tr3("鼠标中键", "滑鼠中鍵", "Middle Click").into(),
        "MouseX1" => crate::i18n::tr3("鼠标侧键 1 (X1)", "滑鼠側鍵 1 (X1)", "Mouse Side 1 (X1)").into(),
        "MouseX2" => crate::i18n::tr3("鼠标侧键 2 (X2)", "滑鼠側鍵 2 (X2)", "Mouse Side 2 (X2)").into(),
        "MouseX3" => crate::i18n::tr3("鼠标侧键 3", "滑鼠側鍵 3", "Mouse Side 3").into(),
        "MouseX4" => crate::i18n::tr3("鼠标侧键 4", "滑鼠側鍵 4", "Mouse Side 4").into(),
        "ContextMenu" => crate::i18n::tr3("菜单键", "選單鍵", "Menu").into(),
        "MediaPlayPause" => crate::i18n::tr3("播放/暂停", "播放/暫停", "Play/Pause").into(),
        "MediaStop" => crate::i18n::tr3("停止播放", "停止播放", "Media Stop").into(),
        "MediaTrackNext" => crate::i18n::tr3("下一曲", "下一曲", "Next Track").into(),
        "MediaTrackPrevious" => crate::i18n::tr3("上一曲", "上一曲", "Previous Track").into(),
        "AudioVolumeMute" => crate::i18n::tr3("静音", "靜音", "Volume Mute").into(),
        "AudioVolumeDown" => crate::i18n::tr3("音量减", "音量減", "Volume Down").into(),
        "AudioVolumeUp" => crate::i18n::tr3("音量加", "音量加", "Volume Up").into(),
        "BrowserBack" => crate::i18n::tr3("浏览器后退", "瀏覽器上一頁", "Browser Back").into(),
        "BrowserForward" => crate::i18n::tr3("浏览器前进", "瀏覽器下一頁", "Browser Forward").into(),
        "BrowserRefresh" => crate::i18n::tr3("浏览器刷新", "瀏覽器重新整理", "Browser Refresh").into(),
        "BrowserStop" => crate::i18n::tr3("浏览器停止", "瀏覽器停止", "Browser Stop").into(),
        "BrowserSearch" => crate::i18n::tr3("搜索键", "搜尋鍵", "Search").into(),
        "BrowserFavorites" => crate::i18n::tr3("收藏夹键", "我的最愛鍵", "Favorites").into(),
        "BrowserHome" => crate::i18n::tr3("主页键", "首頁鍵", "Browser Home").into(),
        "LaunchMail" => crate::i18n::tr3("邮件键", "郵件鍵", "Mail").into(),
        "LaunchMediaPlayer" => crate::i18n::tr3("媒体键", "媒體鍵", "Media Player").into(),
        "LaunchApp1" => crate::i18n::tr3("快捷应用 1", "快捷應用 1", "Launch App 1").into(),
        "LaunchApp2" => crate::i18n::tr3("计算器键", "計算機鍵", "Calculator").into(),
        "IntlBackslash" => "\\".into(),
        "NumpadEnter" => "Num Enter".into(),
        "NumpadEqual" => "Num =".into(),
        "ArrowLeft" => "←".into(),
        "ArrowUp" => "↑".into(),
        "ArrowRight" => "→".into(),
        "ArrowDown" => "↓".into(),
        "Backquote" => "`".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Backslash" => "\\".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "PageUp" => "PgUp".into(),
        "PageDown" => "PgDn".into(),
        "ScrollLock" => "Scroll Lock".into(),
        "NumLock" => "Num Lock".into(),
        "PrintScreen" => "PrtSc".into(),
        "NumpadAdd" => "Num +".into(),
        "NumpadSubtract" => "Num -".into(),
        "NumpadMultiply" => "Num *".into(),
        "NumpadDivide" => "Num /".into(),
        "NumpadDecimal" => "Num .".into(),
        code if code.len() == 7 && code.starts_with("Numpad") => {
            format!("Num {}", &code[6..])
        }
        code => code
            .strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(code)
            .into(),
    });
    parts.push(key);
    Some(parts.join(" + "))
}

fn run(action: AnswerAction) {
    let Some(app) = APP.get().cloned() else {
        return;
    };
    use crate::application::assistant as assistant;
    match action {
        AnswerAction::Focused(focused) => {
            FOCUSED.store(focused, Ordering::Release);
            if !focused {
                assistant::answer_window_blurred(&app);
            }
        }
        AnswerAction::Close => spawn(app, assistant::close_assistant_answer),
        AnswerAction::Fold => {
            assistant::fold_active_session(&app);
        }
        AnswerAction::FoldLanded => {
            assistant::on_fold_landed(&app);
        }
        AnswerAction::ExpandTakenOver => {
            assistant::on_expand_taken_over(&app);
        }
        AnswerAction::CapsuleTakenOver => {
            native_assistant_dock_set_add_hidden(true);
        }
        AnswerAction::SetPinned(pinned) => {
            if let Err(error) = assistant::set_assistant_answer_pinned(app, pinned) {
                eprintln!("[native-answer] {error}");
            }
        }
        AnswerAction::ToggleScreen => {
            assistant::toggle_active_session_screen(&app);
        }
        AnswerAction::ToggleWeb => {
            assistant::toggle_active_session_web(&app);
        }
        AnswerAction::ToggleTts => {
            assistant::toggle_active_session_tts(&app);
        }
        AnswerAction::Copy(text) => {
            tauri::async_runtime::spawn(async move {
                if let Err(error) = crate::commands::dictation::write_clipboard_text_inner(text).await {
                    eprintln!("[native-answer] {error}");
                }
            });
        }
        AnswerAction::Paste => {
            tauri::async_runtime::spawn_blocking(|| {
                #[cfg(windows)]
                crate::windows_native::wait_clipboard_restored();
                #[cfg(target_os = "macos")]
                crate::macos_native::wait_clipboard_restored();
                match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
                    Ok(text) => post_if_started::<AnswerWindow>(Command::Paste(text)),
                    // 剪贴板里不是文字时没有可粘贴的内容。
                    Err(arboard::Error::ContentNotAvailable) => {}
                    Err(error) => eprintln!("[native-answer] 读取剪贴板失败：{error}"),
                }
            });
        }
        AnswerAction::Regenerate => spawn(app, assistant::regenerate_assistant_answer),
        AnswerAction::Insert => spawn(app, assistant::insert_assistant_answer),
        AnswerAction::Send(prompt) => {
            tauri::async_runtime::spawn(async move {
                if let Err(error) =
                    assistant::continue_assistant_answer(app, prompt.clone()).await
                {
                    // 已取消（关窗、重新提问）时草稿不再需要；其余失败把草稿还给用户。
                    let lower = error.to_ascii_lowercase();
                    if !error.contains("已取消") && !lower.contains("cancel") {
                        post_if_started::<AnswerWindow>(Command::RestoreDraft(prompt));
                    }
                }
            });
        }
        AnswerAction::StartVoice => {
            tauri::async_runtime::spawn(async move {
                if let Err(error) = assistant::start_follow_up_voice(app, false).await {
                    eprintln!("[native-answer] {error}");
                }
            });
        }
        AnswerAction::StopVoice => {
            if CAPSULE_ACTIVE.load(Ordering::Acquire) {
                spawn(app, crate::application::dictation::dictation_stop);
            } else {
                spawn(app, assistant::stop_assistant_follow_up_voice);
            }
        }
        AnswerAction::CancelVoice => spawn(app, assistant::cancel_follow_up_voice),
        AnswerAction::ExpandCapsule => {
            assistant::expand_capsule_session(&app);
        }
        AnswerAction::Dragged { bounds, work } => {
            if let Ok(mut anchor) = LAST_ANSWER_ANCHOR.lock() {
                *anchor = Some((bounds, work, true));
            }
        }
        AnswerAction::RespondPermission { request_id, allow } => {
            if let Err(error) = assistant::respond_assistant_permission_inner(&app, &request_id, allow) {
                eprintln!("[native-answer] 处理 ACP 权限回复失败：{error}");
            }
        }
        AnswerAction::OpenLink(url) => {
            // 磁盘探测与 ShellExecuteW / open 均切到阻塞线程池，绝不卡住共享原生悬浮窗 UI 线程。
            tauri::async_runtime::spawn_blocking(move || {
                let base_dir = assistant::active_session_workspace_dir(&app);
                if let Err(error) =
                    crate::commands::common::open_assistant_link(&app, &url, base_dir.as_deref())
                {
                    eprintln!("[native-answer] 打开链接或路径失败：{error}");
                }
            });
        }
        AnswerAction::OpenHistory => {
            assistant::load_assistant_history_into_popup(&app);
        }
        AnswerAction::SelectHistory(id) => {
            assistant::open_history_entry_in_popup(&app, &id);
        }
        AnswerAction::NewSession => {
            assistant::open_blank_session(&app);
        }
    }
}

fn run_dock(action: DockAction) {
    let Some(app) = APP.get().cloned() else {
        return;
    };
    use crate::application::assistant as assistant;
    match action {
        DockAction::ToggleSession(session_id) => {
            assistant::toggle_session_from_dock(&app, &session_id);
        }
        DockAction::CloseSession(session_id) => {
            assistant::close_session_by_id(&app, &session_id);
        }
        DockAction::NewSession {
            add_rect,
            anchored_left,
        } => {
            assistant::start_voice_from_dock_add(&app, add_rect, anchored_left);
        }
        DockAction::BoundsChanged {
            bounds,
            custom_pos,
            edge,
            work,
        } => {
            if let Ok(mut slot) = DOCK_BOUNDS.lock() {
                *slot = Some(bounds);
            }
            if let Ok(mut slot) = DOCK_CUSTOM_POS.lock() {
                *slot = custom_pos;
            }
            if let Ok(mut slot) = DOCK_EDGE.lock() {
                *slot = edge;
            }
            if work.width > 0 && work.height > 0 {
                if let Ok(mut slot) = DOCK_WORK.lock() {
                    *slot = Some(work);
                }
            }
        }
    }
}

fn spawn<F, Fut>(app: AppHandle, f: F)
where
    F: FnOnce(AppHandle) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        if let Err(error) = f(app).await {
            eprintln!("[native-answer] {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_label_reads_like_the_settings_page() {
        assert_eq!(hotkey_label("", false, false, false, false, false), None);
        assert_eq!(
            hotkey_label("KeyD", true, false, true, false, false).as_deref(),
            Some(if cfg!(target_os = "macos") { "⌃ + ⇧ + D" } else { "Ctrl + Shift + D" })
        );
        assert_eq!(
            hotkey_label("AltRight", false, false, false, false, false).as_deref(),
            Some(if cfg!(target_os = "macos") { "右 Option" } else { "右 Alt" })
        );
        assert_eq!(
            hotkey_label("KeyT", false, false, false, false, true).as_deref(),
            Some("Caps Lock + T")
        );
        assert_eq!(
            hotkey_label("Numpad5", false, false, false, false, true).as_deref(),
            Some("Caps Lock + Num 5")
        );
    }
}
