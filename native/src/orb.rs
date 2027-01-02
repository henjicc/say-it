//! 跨平台原生悬浮球（常驻悬浮球 + 鼠标手势待命球统一复用 `sayit_overlay_core::orb::Orb`）。
//! 对齐正式版视觉、运行模式微标、实时波形、快捷回车（5 秒窗口）与拖动位置记忆。
use crate::{
    application::{ExecutionMode, MouseGestureOptions, Page, Preferences, orb_extent_dip},
    delivery::{Origin, Target},
    engine::{Event, Stage},
    overlay_host as host,
    state::{Activity, Studio},
};
use nsh_core::prelude::*;
use sayit_overlay_core::{
    canvas::TextEngine,
    geom::PxRect,
    look::Look,
    orb::{
        Command, Orb, OrbAction, OrbClickAction, OrbContextAction, OrbExecutionMode, OrbMirrors,
        OrbPhase,
    },
    spec::{OverlaySpec, Placement},
};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const ORB_SUBMIT_ENTER_WINDOW_MS: u64 = 5000;
const ORB_SUBMIT_ENTER_PRE_DELAY_MS: u64 = 40;
const ORB_SUBMIT_ENTER_SPINNER_DELAY_MS: u64 = 150;
const ORB_SUBMITTED_FEEDBACK_MS: u64 = 500;
const ORB_FEEDBACK_HIDE_MS: u64 = 1200;
const ORB_EMPTY_FEEDBACK_MS: u64 = 2000;
const ORB_BUSY_FEEDBACK_MS: u64 = 1500;
const ORB_FALLBACK_HIDE_MS: u64 = 3200;
const ORB_ERROR_HIDE_MS: u64 = 3000;
const ORB_CANCELLED_HIDE_MS: u64 = 800;
const ORB_IDLE_STOPPED_HIDE_MS: u64 = 3000;
const ORB_ARMED_INITIAL_MS: u64 = 2000;
const ORB_ARMED_LEAVE_DISMISS_MS: u64 = 2000;
const ORB_ARMED_POLL_MS: u64 = 100;
const ORB_MOVE_DURATION_MS: u32 = 200;
const ORB_RECENT_INJECTED_WINDOW_SECS: u64 = 60;
const MIN_VISIBLE_EDGE_PX: i32 = 16;
const DEFAULT_MARGIN_DIP: f64 = 24.0;
const ORB_REOPEN_SUPPRESS_MS: u64 = 1500;

static MIRRORS: OrbMirrors = OrbMirrors::new();
static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<OrbAction>> = OnceLock::new();
static ORB_DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ORB_LAST_INTERACTION_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ORB_EPOCH_START: OnceLock<Instant> = OnceLock::new();

fn orb_now_ms() -> u64 {
    ORB_EPOCH_START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn mark_orb_interaction() {
    ORB_LAST_INTERACTION_MS.store(orb_now_ms().max(1), std::sync::atomic::Ordering::Release);
}

pub(crate) fn should_suppress_reopen() -> bool {
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
    #[cfg(target_os = "macos")]
    {
        let on_orb = cursor_over_orb() || ORB_DRAGGING.load(std::sync::atomic::Ordering::Acquire);
        let pointer_over_dock = crate::macos_native::pointer_is_over_dock();
        let last = ORB_LAST_INTERACTION_MS.load(std::sync::atomic::Ordering::Acquire);
        let suppression_active =
            last != 0 && orb_now_ms().saturating_sub(last) <= ORB_REOPEN_SUPPRESS_MS;
        on_orb || (!pointer_over_dock && suppression_active)
    }
}

pub(crate) struct OrbWindow;
impl OverlaySpec for OrbWindow {
    const NAME: &'static str = "sayit-nsh-orb";
    const TITLE: &'static str = crate::identity::TITLE_ORB;
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    type Command = Command;
    type Action = OrbAction;
    type Model<T: TextEngine + 'static> = Orb;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Orb {
        Orb::new(dpi, look).with_mirrors(&MIRRORS)
    }
    fn dispatch(action: OrbAction) {
        // 同步在事件线程记录交互与拖拽态，早于 AppKit 主线程的 applicationShouldHandleReopen 竞态窗口。
        match action {
            OrbAction::DragStarted => {
                ORB_DRAGGING.store(true, std::sync::atomic::Ordering::Release);
                mark_orb_interaction();
            }
            OrbAction::DragFinished => {
                ORB_DRAGGING.store(false, std::sync::atomic::Ordering::Release);
                mark_orb_interaction();
            }
            OrbAction::Click(_) | OrbAction::Context(_) => {
                mark_orb_interaction();
            }
        }
        if let Some(tx) = ACTIONS.get() {
            let _ = tx.send(action);
        }
    }
}

#[derive(Clone, Copy)]
struct ArmedGesture {
    target: Option<Target>,
    origin: Origin,
    options: MouseGestureOptions,
}

#[derive(Default)]
struct Controller {
    configured: bool,
    permanent_visible: bool,
    transient_visible: bool,
    busy_only: bool,
    session_active: bool,
    session_transient: bool,
    session_target: Option<Target>,
    recent_injected_target: Option<(Target, Instant)>,
    last_transient_gesture: Option<ArmedGesture>,
    armed: Option<ArmedGesture>,
    armed_epoch: u64,
    pending_submit: Option<(u64, Target)>,
    last_error: Option<String>,
    feedback_epoch: u64,
    dragging: bool,
    wave_peaks: [f32; 5],
    last_size_percent: i32,
    last_opacity: i32,
    last_mode: Option<ExecutionMode>,
}

thread_local! {
    static CTRL: RefCell<Controller> = RefCell::new(Controller::default());
}

pub(crate) fn execution_mode_to_orb(mode: ExecutionMode) -> OrbExecutionMode {
    match mode {
        ExecutionMode::Custom => OrbExecutionMode::Custom,
        ExecutionMode::Local => OrbExecutionMode::Local,
        ExecutionMode::Cloud => OrbExecutionMode::Cloud,
    }
}

pub(crate) fn execution_mode_from_orb(mode: OrbExecutionMode) -> ExecutionMode {
    match mode {
        OrbExecutionMode::Custom => ExecutionMode::Custom,
        OrbExecutionMode::Local => ExecutionMode::Local,
        OrbExecutionMode::Cloud => ExecutionMode::Cloud,
    }
}

pub(crate) fn monitor_metrics_at(x: i32, y: i32) -> (PxRect, PxRect, u32) {
    host::monitor_metrics_at(x, y)
}

pub(crate) fn primary_monitor_metrics() -> (PxRect, PxRect, u32) {
    host::primary_monitor_metrics()
}

pub(crate) fn point_on_any_monitor(x: i32, y: i32) -> bool {
    host::point_on_any_monitor(x, y)
}

fn orb_physical_size(size_percent: i32, monitor: PxRect, dpi: u32) -> i32 {
    let scale = f64::from(dpi.max(96)) / 96.0;
    let short_dip = (f64::from(monitor.width) / scale)
        .min(f64::from(monitor.height) / scale)
        .max(320.0) as f32;
    let dip = orb_extent_dip(size_percent, short_dip);
    (f64::from(dip) * scale).round().max(28.0) as i32
}

fn clamp_origin(x: i32, y: i32, size: i32, work: PxRect) -> (i32, i32) {
    let min_x = work.x - (size - MIN_VISIBLE_EDGE_PX).max(0);
    let max_x = (work.right() - MIN_VISIBLE_EDGE_PX.min(size)).max(work.x);
    let min_y = work.y - (size - MIN_VISIBLE_EDGE_PX).max(0);
    let max_y = (work.bottom() - MIN_VISIBLE_EDGE_PX.min(size)).max(work.y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

fn clamp_fully_inside(x: i32, y: i32, size: i32, work: PxRect) -> (i32, i32) {
    let max_x = (work.right() - size).max(work.x);
    let max_y = (work.bottom() - size).max(work.y);
    (x.clamp(work.x, max_x), y.clamp(work.y, max_y))
}

fn position_is_on_a_monitor(x: i32, y: i32, size: i32, monitors: &[PxRect]) -> bool {
    let right = x.saturating_add(size);
    let bottom = y.saturating_add(size);
    monitors.iter().any(|monitor| {
        let visible_width = right.min(monitor.right()).saturating_sub(x.max(monitor.x));
        let visible_height = bottom.min(monitor.bottom()).saturating_sub(y.max(monitor.y));
        visible_width >= MIN_VISIBLE_EDGE_PX && visible_height >= MIN_VISIBLE_EDGE_PX
    })
}

fn default_permanent_rect(size_percent: i32, saved: Option<(i32, i32)>) -> (i32, i32, i32) {
    if let Some((sx, sy)) = saved {
        let monitors = host::all_monitor_rects();
        // 先用主屏或最近屏的物理尺寸估算球体矩形，避免左/上贴边（负坐标）被单点检测误判离屏。
        let (_work, monitor, dpi) = monitor_metrics_at(sx, sy);
        let size = orb_physical_size(size_percent, monitor, dpi);
        let on_monitor = if monitors.is_empty() {
            point_on_any_monitor(sx, sy)
                || point_on_any_monitor(sx + size / 2, sy + size / 2)
        } else {
            position_is_on_a_monitor(sx, sy, size, &monitors)
        };
        if on_monitor {
            let (cx, cy) = (sx + size / 2, sy + size / 2);
            let (work, monitor, dpi) = monitor_metrics_at(cx, cy);
            let size = orb_physical_size(size_percent, monitor, dpi);
            let (x, y) = clamp_origin(sx, sy, size, work);
            return (x, y, size);
        }
    }
    let (work, monitor, dpi) = primary_monitor_metrics();
    let size = orb_physical_size(size_percent, monitor, dpi);
    let margin = (DEFAULT_MARGIN_DIP * f64::from(dpi) / 96.0).round() as i32;
    // 默认停靠屏幕右中位置，对齐正式版 floating_orb.rs。
    let (x, y) = clamp_fully_inside(
        work.right() - size - margin,
        work.y + (work.height - size) / 2,
        size,
        work,
    );
    (x, y, size)
}

fn cursor_near_rect((cx, cy): (i32, i32), size_percent: i32) -> (i32, i32, i32) {
    let (work, monitor, dpi) = monitor_metrics_at(cx, cy);
    let size = orb_physical_size(size_percent, monitor, dpi);
    // 临时待命球以光标为中心展开，夹紧在显示器工作区内，对齐正式版。
    let (x, y) = clamp_fully_inside(cx - size / 2, cy - size / 2, size, work);
    (x, y, size)
}

pub(crate) fn is_armed() -> bool {
    CTRL.with(|cell| cell.borrow().armed.is_some())
}

pub(crate) fn cursor_over_orb() -> bool {
    let Some((x, y, size)) = MIRRORS.rect() else {
        return false;
    };
    if !MIRRORS.is_visible() {
        return false;
    }
    let Some((px, py)) = host::cursor_pos() else {
        return false;
    };
    px >= x && px < x + size && py >= y && py < y + size
}

pub(crate) fn current_rect_and_work() -> Option<(PxRect, PxRect)> {
    let (x, y, size) = MIRRORS.rect()?;
    let (work, _, _) = monitor_metrics_at(x + size / 2, y + size / 2);
    Some((PxRect::new(x, y, size, size), work))
}

fn ensure_configured(ctrl: &mut Controller, prefs: &Preferences, rect: Option<(i32, i32, i32)>) {
    let (x, y, size) = rect.unwrap_or_else(|| default_permanent_rect(prefs.orb.size, prefs.orb.position));
    let opacity = prefs.orb.opacity.clamp(40, 100);
    let mode = execution_mode_to_orb(prefs.execution);
    MIRRORS.set_rect(x, y, size);
    host::post::<OrbWindow>(Command::SetRect { x, y, size });
    host::post::<OrbWindow>(Command::SetOpacity(opacity as f32 / 100.0));
    host::post::<OrbWindow>(Command::SetExecutionMode(mode));
    ctrl.configured = true;
    ctrl.last_size_percent = prefs.orb.size;
    ctrl.last_opacity = opacity;
    ctrl.last_mode = Some(prefs.execution);
}

fn set_orb_phase(phase: OrbPhase, transient: bool, can_submit: bool, interactive: bool) {
    host::post_if_started::<OrbWindow>(Command::SetState {
        phase,
        transient,
        can_submit,
    });
    host::post_if_started::<OrbWindow>(Command::SetInteractive(interactive));
}

fn show_orb_window() {
    MIRRORS.set_visible(true);
    host::post_if_started::<OrbWindow>(Command::Show);
}

fn hide_orb_window() {
    MIRRORS.set_visible(false);
    host::post_if_started::<OrbWindow>(Command::Hide);
}

fn settle_to_rest(s: Studio) {
    let prefs = s.prefs.get_untracked();
    let want_permanent =
        prefs.orb.enabled && !prefs.needs_setup && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        let was_transient = ctrl.transient_visible || ctrl.session_transient;
        ctrl.session_active = false;
        ctrl.session_transient = false;
        ctrl.busy_only = false;
        ctrl.session_target = None;
        ctrl.armed = None;
        ctrl.pending_submit = None;
        ctrl.last_error = None;
        if want_permanent {
            ctrl.permanent_visible = true;
            ctrl.transient_visible = false;
            if !ctrl.configured {
                ensure_configured(&mut ctrl, &prefs, None);
            } else if was_transient {
                // 从手势待命球/临时球回落到常驻球时，以 200ms 动画平滑归位。
                let (x, y, size) = default_permanent_rect(prefs.orb.size, prefs.orb.position);
                MIRRORS.set_rect(x, y, size);
                host::post_if_started::<OrbWindow>(Command::AnimateTo {
                    x,
                    y,
                    duration_ms: ORB_MOVE_DURATION_MS,
                });
            }
            set_orb_phase(OrbPhase::Idle, false, false, true);
            show_orb_window();
        } else {
            ctrl.permanent_visible = false;
            ctrl.transient_visible = false;
            set_orb_phase(OrbPhase::Idle, false, false, false);
            hide_orb_window();
        }
    });
}

fn schedule_settle(s: Studio, epoch: u64, delay_ms: u64) {
    s.spawn_app(async move {
        timer(Duration::from_millis(delay_ms)).await;
        let still_same = CTRL.with(|cell| {
            let ctrl = cell.borrow();
            ctrl.feedback_epoch == epoch && !ctrl.session_active && ctrl.armed.is_none()
        });
        if still_same {
            settle_to_rest(s);
        }
    });
}

/// 本次外部听写是否由悬浮球承接视觉反馈（避免胶囊与悬浮球同时弹出）。
/// - 悬浮球主动点击或临时手势待命球触发时恒由悬浮球承接；
/// - 常驻悬浮球已开启时，听写快捷键与直接手势也复用悬浮球（对齐正式版 `shortcut_uses_floating_orb`）；
/// - 智能助手快捷键始终走胶囊/回答窗，不走悬浮球。
pub(crate) fn should_drive_orb(s: Studio, origin: Origin) -> bool {
    if matches!(origin, Origin::Assistant(_) | Origin::DockAsk) {
        return false;
    }
    if origin == Origin::Orb {
        return true;
    }
    let permanent_enabled = s.prefs.with_untracked(|p| p.orb.enabled && !p.needs_setup)
        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    permanent_enabled
        || CTRL.with(|cell| {
            let ctrl = cell.borrow();
            ctrl.transient_visible && !ctrl.busy_only
        })
}

pub(crate) fn dismiss_transient_if_idle(s: Studio) {
    let should_settle = CTRL.with(|cell| {
        let ctrl = cell.borrow();
        ctrl.transient_visible && !ctrl.session_active && ctrl.armed.is_none()
    });
    if should_settle {
        settle_to_rest(s);
    }
}

pub(crate) fn is_session_active() -> bool {
    CTRL.with(|cell| cell.borrow().session_active)
}

pub(crate) fn current_session_epoch() -> u64 {
    CTRL.with(|cell| cell.borrow().feedback_epoch)
}

pub(crate) fn begin_session(s: Studio, target: Option<Target>) {
    let prefs = s.prefs.get_untracked();
    let permanent_enabled = prefs.orb.enabled
        && !prefs.needs_setup
        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        ctrl.armed_epoch = ctrl.armed_epoch.wrapping_add(1);
        ctrl.armed = None;
        ctrl.pending_submit = None;
        ctrl.last_error = None;
        let from_gesture = ctrl.transient_visible && !ctrl.busy_only;
        ctrl.busy_only = false;
        // 手势唤出的悬浮球即便常驻球已开启也保持 session_transient = true，支持右键关闭回车提示与原地重武装。
        let transient = !permanent_enabled || from_gesture;
        if !ctrl.configured {
            ensure_configured(&mut ctrl, &prefs, None);
        }
        ctrl.session_active = true;
        ctrl.session_transient = transient;
        ctrl.session_target = target;
        ctrl.wave_peaks = [0.0; 5];
        if transient {
            ctrl.transient_visible = true;
            if permanent_enabled {
                ctrl.permanent_visible = true;
            }
        } else {
            ctrl.permanent_visible = true;
            ctrl.transient_visible = false;
        }
        set_orb_phase(OrbPhase::Recording, transient, false, true);
        show_orb_window();
    });
}

pub(crate) fn update_session(event: &Event) {
    let (active, transient) = CTRL.with(|cell| {
        let c = cell.borrow();
        (c.session_active, c.session_transient)
    });
    if !active {
        return;
    }
    match event {
        Event::Processing(stage) => {
            let phase = if *stage == Stage::Smart {
                OrbPhase::SmartProcessing
            } else {
                OrbPhase::Processing
            };
            set_orb_phase(phase, transient, false, true);
        }
        Event::Level(level, _) => {
            let peaks = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.wave_peaks.rotate_left(1);
                ctrl.wave_peaks[4] = *level;
                ctrl.wave_peaks.to_vec()
            });
            host::post_if_started::<OrbWindow>(Command::SetWaveform {
                level: *level,
                peaks,
            });
        }
        _ => {}
    }
}

pub(crate) fn finish_session(
    s: Studio,
    result: &Result<String, String>,
    cancelled: bool,
    fallback: bool,
    auto_enter: bool,
    auto_enter_failed: bool,
) {
    let (was_active, transient, target, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active {
            return (false, false, None, 0);
        }
        ctrl.session_active = false;
        ctrl.last_error = None;
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        (
            true,
            ctrl.session_transient,
            ctrl.session_target.take(),
            ctrl.feedback_epoch,
        )
    });
    if !was_active {
        return;
    }
    if cancelled {
        set_orb_phase(OrbPhase::Cancelled, transient, false, true);
        schedule_settle(s, epoch, ORB_CANCELLED_HIDE_MS);
        return;
    }
    if fallback {
        set_orb_phase(OrbPhase::Fallback, transient, false, true);
        schedule_settle(s, epoch, ORB_FALLBACK_HIDE_MS);
        return;
    }
    match result {
        Ok(text) if !text.trim().is_empty() => {
            if let Some(injected_target) = target {
                CTRL.with(|cell| {
                    cell.borrow_mut().recent_injected_target = Some((injected_target, Instant::now()));
                });
            }
            if auto_enter_failed {
                CTRL.with(|cell| {
                    cell.borrow_mut().last_error = Some("文本已注入，但自动发送回车失败".into());
                });
                set_orb_phase(OrbPhase::Error, transient, false, true);
                schedule_settle(s, epoch, ORB_ERROR_HIDE_MS);
            } else if auto_enter {
                set_orb_phase(OrbPhase::Submitted, transient, false, true);
                if transient {
                    schedule_rearm_or_settle(s, epoch, ORB_SUBMITTED_FEEDBACK_MS);
                } else {
                    schedule_settle(s, epoch, ORB_SUBMITTED_FEEDBACK_MS);
                }
            } else if let Some(submit_target) = target {
                // 非自动回车时开放 5 秒快捷回车点击窗口。
                CTRL.with(|cell| {
                    cell.borrow_mut().pending_submit = Some((epoch, submit_target));
                });
                set_orb_phase(OrbPhase::Success, transient, true, true);
                schedule_settle(s, epoch, ORB_SUBMIT_ENTER_WINDOW_MS);
            } else {
                set_orb_phase(OrbPhase::Success, transient, false, true);
                schedule_settle(s, epoch, ORB_FEEDBACK_HIDE_MS);
            }
        }
        Ok(_) => {
            // 空识别对齐正式版 dictation.rs:4509-4510：悬浮球进入 Success 态保持 2000ms，不另弹通知窗。
            set_orb_phase(OrbPhase::Success, transient, false, true);
            schedule_settle(s, epoch, ORB_EMPTY_FEEDBACK_MS);
        }
        Err(err) => {
            CTRL.with(|cell| {
                cell.borrow_mut().last_error = Some(err.clone());
            });
            set_orb_phase(OrbPhase::Error, transient, false, true);
            schedule_settle(s, epoch, ORB_ERROR_HIDE_MS);
        }
    }
}

fn resolve_orb_error_detail(stored: Option<String>) -> String {
    stored
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "语音处理失败，请查看设置或历史记录".into())
}

pub(crate) fn finish_raw_fallback(
    s: Studio,
    expected_epoch: u64,
    phase: OrbPhase,
    delay_ms: u64,
    error_detail: Option<String>,
) {
    let (was_active, transient, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active || ctrl.feedback_epoch != expected_epoch {
            return (false, false, 0);
        }
        ctrl.session_active = false;
        ctrl.session_target = None;
        ctrl.last_error = if phase == OrbPhase::Error {
            error_detail
        } else {
            None
        };
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        (true, ctrl.session_transient, ctrl.feedback_epoch)
    });
    if !was_active {
        return;
    }
    set_orb_phase(phase, transient, false, true);
    schedule_settle(s, epoch, delay_ms);
}

pub(crate) fn finish_idle_stopped(s: Studio) {
    let (was_active, transient, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active {
            return (false, false, 0);
        }
        ctrl.session_active = false;
        ctrl.session_target = None;
        ctrl.last_error = None;
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        (true, ctrl.session_transient, ctrl.feedback_epoch)
    });
    if !was_active {
        return;
    }
    set_orb_phase(OrbPhase::Cancelled, transient, false, true);
    schedule_settle(s, epoch, ORB_IDLE_STOPPED_HIDE_MS);
}

/// 悬浮球听写命中自动意图转交智能助手回答窗时，立刻退回常驻待机或隐藏，不展示 3 秒取消反馈态。
pub(crate) fn finish_assistant_handoff(s: Studio) {
    let was_active = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active {
            return false;
        }
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        true
    });
    if was_active {
        settle_to_rest(s);
    }
}

fn schedule_rearm_or_settle(s: Studio, epoch: u64, delay_ms: u64) {
    s.spawn_app(async move {
        timer(Duration::from_millis(delay_ms)).await;
        let next = CTRL.with(|cell| {
            let ctrl = cell.borrow();
            if ctrl.feedback_epoch != epoch || ctrl.session_active || ctrl.armed.is_some() {
                return None;
            }
            Some(ctrl.last_transient_gesture)
        });
        let Some(gesture) = next else { return };
        if let Some(g) = gesture
            && let Some((x, y, size)) = MIRRORS.rect()
            && !s.exiting.get()
            && s.busy.get_untracked().is_none()
        {
            let next_target = Target::foreground()
                .filter(|t| !t.is_own_process())
                .or_else(|| g.target.filter(|t| t.is_alive()));
            show_transient_armed(s, (x + size / 2, y + size / 2), next_target, g.origin, g.options);
        } else {
            settle_to_rest(s);
        }
    });
}

pub(crate) fn show_busy_feedback(s: Studio) {
    let (transient, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if ctrl.session_active || (!ctrl.permanent_visible && !ctrl.transient_visible) {
            return (false, 0);
        }
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        (ctrl.transient_visible, ctrl.feedback_epoch)
    });
    if epoch == 0 {
        return;
    }
    set_orb_phase(OrbPhase::Busy, transient, false, true);
    schedule_settle(s, epoch, ORB_BUSY_FEEDBACK_MS);
}

pub(crate) fn show_busy_at(s: Studio, cursor_pos: (i32, i32)) {
    if s.preview || s.exiting.get() {
        return;
    }
    let prefs = s.prefs.get_untracked();
    let rect = cursor_near_rect(cursor_pos, prefs.orb.size);
    let (transient, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if ctrl.session_active {
            return (false, 0);
        }
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        if ctrl.configured && (ctrl.permanent_visible || ctrl.transient_visible) {
            MIRRORS.set_rect(rect.0, rect.1, rect.2);
            host::post_if_started::<OrbWindow>(Command::AnimateTo {
                x: rect.0,
                y: rect.1,
                duration_ms: ORB_MOVE_DURATION_MS,
            });
        } else {
            ensure_configured(&mut ctrl, &prefs, Some(rect));
        }
        ctrl.transient_visible = true;
        ctrl.busy_only = true;
        show_orb_window();
        (true, ctrl.feedback_epoch)
    });
    if epoch == 0 {
        return;
    }
    set_orb_phase(OrbPhase::Busy, transient, false, true);
    schedule_settle(s, epoch, ORB_BUSY_FEEDBACK_MS);
}

/// 鼠标手势处于「直接开始或停止」模式且常驻球关闭时，在光标附近弹出临时悬浮球承接本次会话。
pub(crate) fn prepare_transient_direct(
    s: Studio,
    cursor_pos: (i32, i32),
    target: Option<Target>,
    origin: Origin,
    options: MouseGestureOptions,
) {
    if s.preview || s.exiting.get() {
        return;
    }
    let prefs = s.prefs.get_untracked();
    let permanent_enabled = prefs.orb.enabled
        && !prefs.needs_setup
        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    let rect = cursor_near_rect(cursor_pos, prefs.orb.size);
    CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        ctrl.armed_epoch = ctrl.armed_epoch.wrapping_add(1);
        ctrl.armed = None;
        ctrl.pending_submit = None;
        if permanent_enabled && ctrl.configured && ctrl.permanent_visible {
            MIRRORS.set_rect(rect.0, rect.1, rect.2);
            host::post_if_started::<OrbWindow>(Command::AnimateTo {
                x: rect.0,
                y: rect.1,
                duration_ms: ORB_MOVE_DURATION_MS,
            });
        } else {
            ensure_configured(&mut ctrl, &prefs, Some(rect));
        }
        ctrl.transient_visible = true;
        ctrl.busy_only = false;
        ctrl.last_transient_gesture = Some(ArmedGesture {
            target,
            origin,
            options,
        });
        show_orb_window();
    });
}

/// 鼠标晃动 / 连续点击处于「显示悬浮球，点击后开始」模式时，在光标附近弹出一颗待命原生 Direct2D 悬浮球。
pub(crate) fn show_transient_armed(
    s: Studio,
    cursor_pos: (i32, i32),
    target: Option<Target>,
    origin: Origin,
    options: MouseGestureOptions,
) {
    if s.preview || s.exiting.get() {
        return;
    }
    if s.busy.get_untracked().is_some() {
        show_busy_feedback(s);
        return;
    }
    let prefs = s.prefs.get_untracked();
    let rect = cursor_near_rect(cursor_pos, prefs.orb.size);
    let epoch = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        ctrl.armed_epoch = ctrl.armed_epoch.wrapping_add(1);
        ctrl.pending_submit = None;
        if ctrl.configured && (ctrl.permanent_visible || ctrl.transient_visible) {
            MIRRORS.set_rect(rect.0, rect.1, rect.2);
            host::post_if_started::<OrbWindow>(Command::AnimateTo {
                x: rect.0,
                y: rect.1,
                duration_ms: ORB_MOVE_DURATION_MS,
            });
        } else {
            ensure_configured(&mut ctrl, &prefs, Some(rect));
        }
        ctrl.transient_visible = true;
        let g = ArmedGesture {
            target,
            origin,
            options,
        };
        ctrl.armed = Some(g);
        ctrl.last_transient_gesture = Some(g);
        set_orb_phase(OrbPhase::Armed, true, false, true);
        show_orb_window();
        ctrl.armed_epoch
    });
    s.spawn_app(async move {
        let opened_at = Instant::now();
        let mut ever_hovered = false;
        let mut away_since: Option<Instant> = None;
        loop {
            timer(Duration::from_millis(ORB_ARMED_POLL_MS)).await;
            let (still_armed, dragging) = CTRL.with(|cell| {
                let c = cell.borrow();
                (c.armed_epoch == epoch && c.armed.is_some() && !c.session_active, c.dragging)
            });
            if !still_armed || s.exiting.get() {
                return;
            }
            if s.busy.get_untracked().is_some()
                || s.prefs.with_untracked(|p| p.mouse_gesture) != options
            {
                settle_to_rest(s);
                return;
            }
            let menu_open = s.orb_menu.try_get() == Some(true);
            let hovered = cursor_over_orb();
            if hovered {
                ever_hovered = true;
            }
            if hovered || dragging || menu_open {
                away_since = None;
                continue;
            }
            if ever_hovered {
                let start = *away_since.get_or_insert_with(Instant::now);
                if start.elapsed() >= Duration::from_millis(ORB_ARMED_LEAVE_DISMISS_MS) {
                    settle_to_rest(s);
                    return;
                }
            } else if opened_at.elapsed() >= Duration::from_millis(ORB_ARMED_INITIAL_MS) {
                settle_to_rest(s);
                return;
            }
        }
    });
}

fn handle_action(s: Studio, action: OrbAction) {
    // 开发者「原生窗口测试」预览悬浮球期间禁止触发真实听写、菜单或回写位置偏好。
    if crate::developer::is_orb_preview() {
        return;
    }
    match action {
        OrbAction::DragStarted => {
            ORB_DRAGGING.store(true, std::sync::atomic::Ordering::Release);
            mark_orb_interaction();
            crate::orb_menu::hide();
            CTRL.with(|cell| cell.borrow_mut().dragging = true);
        }
        OrbAction::DragFinished => {
            ORB_DRAGGING.store(false, std::sync::atomic::Ordering::Release);
            mark_orb_interaction();
            let (was_dragging, save_permanent) = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                let dragged = std::mem::replace(&mut ctrl.dragging, false);
                (dragged, ctrl.permanent_visible && !ctrl.transient_visible)
            });
            if was_dragging
                && let Some((x, y, sz)) = MIRRORS.rect()
            {
                let (work, _, _) = monitor_metrics_at(x + sz / 2, y + sz / 2);
                let (cx, cy) = clamp_origin(x, y, sz, work);
                if (cx, cy) != (x, y) {
                    MIRRORS.set_rect(cx, cy, sz);
                    host::post_if_started::<OrbWindow>(Command::MoveTo { x: cx, y: cy });
                }
                if save_permanent {
                    s.prefs.update(|p| p.orb.position = Some((cx, cy)));
                }
            }
        }
        OrbAction::Click(OrbClickAction::Activate) => {
            mark_orb_interaction();
            crate::orb_menu::hide();
            if s.audio_busy_untracked() && !s.is_dev_smart_test_untracked() {
                show_busy_feedback(s);
                return;
            }
            let transient_gesture = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                if let Some(g) = ctrl.armed.take() {
                    return Some(g);
                }
                if ctrl.transient_visible && !ctrl.busy_only && !ctrl.session_active {
                    ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                    ctrl.pending_submit = None;
                    ctrl.last_error = None;
                    return ctrl.last_transient_gesture;
                }
                None
            });
            if let Some(gesture) = transient_gesture {
                // 若前台已切到其他外部窗口则自动跟进最新前台目标；仍为本进程时校验旧目标存活，无目标时走悬浮球剪贴板兜底。
                let fg = Target::foreground().filter(|t| !t.is_own_process());
                let active_target = fg.or_else(|| gesture.target.filter(|t| t.is_alive()));
                let resolved = active_target.unwrap_or_else(Target::empty);
                crate::delivery::start_external(s, resolved, gesture.origin);
                if s.busy.get_untracked().is_none() {
                    settle_to_rest(s);
                }
                return;
            }
            // 常驻悬浮球点击：探测焦点可编辑性，必要时临时鼠标穿透转发点击激活下方输入框（60s 同窗续录保护）。
            let initial_target = Target::foreground();
            let recent = CTRL.with(|cell| cell.borrow().recent_injected_target);
            s.spawn_app(async move {
                let editability = if let Some(t) = initial_target {
                    match tokio::time::timeout(
                        Duration::from_millis(180),
                        nsh_core::element::blocking(move || crate::delivery::probe_target_editability(t)),
                    )
                    .await
                    {
                        Ok(Ok(v)) => v,
                        _ => None,
                    }
                } else {
                    None
                };
                if s.exiting.get()
                    || (s.audio_busy_untracked() && !s.is_dev_smart_test_untracked())
                {
                    if !s.exiting.get() {
                        show_busy_feedback(s);
                    }
                    return;
                }
                let should_forward = match editability {
                    Some(true) => false,
                    Some(false) => true,
                    None => !matches!(
                        (initial_target, recent),
                        (Some(cur), Some((prev, at)))
                            if at.elapsed() <= Duration::from_secs(ORB_RECENT_INJECTED_WINDOW_SECS)
                                && cur.same_window(prev)
                    ),
                };
                let target = if should_forward {
                    set_orb_phase(OrbPhase::Moving, false, false, false);
                    timer(Duration::from_millis(16)).await;
                    let _ = nsh_core::element::blocking(forward_left_click_at_cursor).await;
                    timer(Duration::from_millis(80)).await;
                    host::post_if_started::<OrbWindow>(Command::SetInteractive(true));
                    Target::foreground().or(initial_target)
                } else {
                    initial_target
                };
                if s.exiting.get()
                    || (s.audio_busy_untracked() && !s.is_dev_smart_test_untracked())
                {
                    if !s.exiting.get() {
                        show_busy_feedback(s);
                    }
                    return;
                }
                let resolved = target.unwrap_or_else(Target::empty);
                crate::delivery::start_external(s, resolved, Origin::Orb);
                if s.busy.get_untracked().is_none() {
                    set_orb_phase(OrbPhase::Idle, false, false, true);
                }
            });
        }
        OrbAction::Click(OrbClickAction::Stop) => {
            mark_orb_interaction();
            if s.busy.get_untracked() == Some((Page::Dictation, Activity::Mic)) {
                s.stop();
            }
        }
        OrbAction::Click(OrbClickAction::Submit) => {
            mark_orb_interaction();
            let pending = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                let target = ctrl.pending_submit.take().map(|(_, t)| t);
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                (target, ctrl.session_transient, ctrl.feedback_epoch)
            });
            let (Some(target), transient, epoch) = pending else {
                return;
            };
            // 延迟 150ms 再展示旋转态，避免快速回车闪烁；先等 40ms 再派发 Enter。
            let spinner_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let spinner_flag = spinner_done.clone();
            s.spawn_app(async move {
                timer(Duration::from_millis(ORB_SUBMIT_ENTER_SPINNER_DELAY_MS)).await;
                if !spinner_flag.load(std::sync::atomic::Ordering::Acquire) {
                    let still_current = CTRL.with(|cell| {
                        let ctrl = cell.borrow();
                        ctrl.feedback_epoch == epoch && !ctrl.session_active && ctrl.armed.is_none()
                    });
                    if still_current {
                        set_orb_phase(OrbPhase::Submitting, transient, false, false);
                    }
                }
            });
            s.spawn_app(async move {
                timer(Duration::from_millis(ORB_SUBMIT_ENTER_PRE_DELAY_MS)).await;
                let res = nsh_core::element::blocking(move || crate::delivery::submit_enter(target))
                    .await
                    .unwrap_or_else(|_| Err("回车发送线程异常退出".into()));
                spinner_done.store(true, std::sync::atomic::Ordering::Release);
                if s.exiting.get() {
                    return;
                }
                let still_current = CTRL.with(|cell| {
                    let ctrl = cell.borrow();
                    ctrl.feedback_epoch == epoch && !ctrl.session_active && ctrl.armed.is_none()
                });
                if !still_current {
                    return;
                }
                match res {
                    Ok(()) => {
                        s.clear_previous_delivery();
                        set_orb_phase(OrbPhase::Submitted, transient, false, true);
                        if transient {
                            schedule_rearm_or_settle(s, epoch, ORB_SUBMITTED_FEEDBACK_MS);
                        } else {
                            schedule_settle(s, epoch, ORB_SUBMITTED_FEEDBACK_MS);
                        }
                    }
                    Err(err) => {
                        CTRL.with(|cell| {
                            cell.borrow_mut().last_error = Some(format!("发送回车失败：{err}"));
                        });
                        set_orb_phase(OrbPhase::Error, transient, false, true);
                        schedule_settle(s, epoch, ORB_ERROR_HIDE_MS);
                    }
                }
            });
        }
        OrbAction::Click(OrbClickAction::ShowError) => {
            let err = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                ctrl.last_error.take()
            });
            settle_to_rest(s);
            let detail = resolve_orb_error_detail(err);
            // 若主窗已为同一错误挂载恢复按钮（如查看历史/复制原文），保留操作并刷新报错持久条。
            let has_matching_action = s
                .toast_action
                .with(|a| a.as_ref().is_some_and(|(m, _, _)| m == &detail));
            if has_matching_action {
                s.toast_tone
                    .set(Some((detail.clone(), crate::state::ToastTone::Err)));
                s.message.set(detail);
                s.message_seq.update(|n| *n = n.wrapping_add(1));
            } else {
                s.show_error(detail);
            }
            crate::studio_window(s);
        }
        OrbAction::Context(OrbContextAction::Cancel) => {
            if matches!(
                s.busy.get_untracked(),
                Some((
                    Page::Dictation,
                    Activity::Preparing | Activity::Mic | Activity::Processing
                ))
            ) {
                s.cancel_active();
            }
        }
        OrbAction::Context(OrbContextAction::DismissError) => {
            CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                ctrl.pending_submit = None;
                ctrl.last_error = None;
            });
            settle_to_rest(s);
        }
        OrbAction::Context(OrbContextAction::DismissSubmit) => {
            let (transient, had_submit, epoch) = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                let had_submit = ctrl.pending_submit.take().is_some();
                (ctrl.session_transient, had_submit, ctrl.feedback_epoch)
            });
            if transient && had_submit {
                schedule_rearm_or_settle(s, epoch, 0);
            } else {
                settle_to_rest(s);
            }
        }
        OrbAction::Context(OrbContextAction::Menu) => {
            mark_orb_interaction();
            crate::orb_menu::open(s);
        }
    }
}

pub(crate) fn shutdown() {
    ORB_DRAGGING.store(false, std::sync::atomic::Ordering::Release);
    crate::orb_menu::hide();
    CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.configured = false;
        ctrl.session_active = false;
        ctrl.session_transient = false;
        ctrl.busy_only = false;
        ctrl.armed = None;
        ctrl.pending_submit = None;
        ctrl.last_error = None;
        ctrl.permanent_visible = false;
        ctrl.transient_visible = false;
    });
    hide_orb_window();
}

/// 开发者「原生窗口测试」收起后恢复真实悬浮球的位置、大小、透明度与显隐状态。
pub(crate) fn restore_after_preview(s: Studio) {
    let prefs = s.prefs.get_untracked();
    let want_visible =
        prefs.orb.enabled && !prefs.needs_setup && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    let opacity = prefs.orb.opacity.clamp(40, 100);
    let (x, y, sz) = default_permanent_rect(prefs.orb.size, prefs.orb.position);
    MIRRORS.set_rect(x, y, sz);
    host::post_if_started::<OrbWindow>(Command::SetRect { x, y, size: sz });
    host::post_if_started::<OrbWindow>(Command::SetOpacity(opacity as f32 / 100.0));
    host::post_if_started::<OrbWindow>(Command::SetExecutionMode(execution_mode_to_orb(
        prefs.execution,
    )));
    host::post_if_started::<OrbWindow>(Command::SetState {
        phase: OrbPhase::Idle,
        transient: false,
        can_submit: false,
    });
    if want_visible {
        host::post_if_started::<OrbWindow>(Command::Show);
    } else {
        host::post_if_started::<OrbWindow>(Command::Hide);
    }
}

pub fn attach(s: Studio) {
    if s.preview {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = ACTIONS.set(tx);
    spawn(async move {
        while let Some(action) = rx.recv().await {
            if s.exiting.get() {
                continue;
            }
            handle_action(s, action);
        }
    });
    let orb_state = computed(move || {
        let modal_blocking = s.modal.get() == Some(crate::onboarding::DIALOG);
        s.prefs.with(|p| {
            (
                p.orb.enabled && !p.needs_setup && !modal_blocking,
                p.orb.size,
                p.orb.opacity,
                p.execution,
            )
        })
    });
    effect(move || {
        if s.exiting.get() {
            return;
        }
        let (want_visible, size_percent, opacity, mode) = orb_state.get();
        let prefs = s.prefs.get_untracked();
        let saved_pos = prefs.orb.position;
        CTRL.with(|cell| {
            let mut ctrl = cell.borrow_mut();
            if ctrl.last_mode != Some(mode) {
                ctrl.last_mode = Some(mode);
                host::post_if_started::<OrbWindow>(Command::SetExecutionMode(
                    execution_mode_to_orb(mode),
                ));
            }
            let opacity = opacity.clamp(40, 100);
            if ctrl.last_opacity != opacity {
                ctrl.last_opacity = opacity;
                host::post_if_started::<OrbWindow>(Command::SetOpacity(opacity as f32 / 100.0));
            }
            if ctrl.configured && ctrl.last_size_percent != size_percent {
                ctrl.last_size_percent = size_percent;
                let (cx, cy) = MIRRORS
                    .rect()
                    .map(|(x, y, sz)| (x + sz / 2, y + sz / 2))
                    .unwrap_or_else(|| {
                        let (x, y, sz) = default_permanent_rect(size_percent, saved_pos);
                        (x + sz / 2, y + sz / 2)
                    });
                let (work, monitor, dpi) = monitor_metrics_at(cx, cy);
                let next_size = orb_physical_size(size_percent, monitor, dpi);
                let (nx, ny) = clamp_origin(cx - next_size / 2, cy - next_size / 2, next_size, work);
                MIRRORS.set_rect(nx, ny, next_size);
                host::post_if_started::<OrbWindow>(Command::SetRect {
                    x: nx,
                    y: ny,
                    size: next_size,
                });
            }
            if want_visible {
                if !ctrl.configured {
                    ensure_configured(&mut ctrl, &prefs, None);
                }
                if !ctrl.permanent_visible {
                    ctrl.permanent_visible = true;
                    if !ctrl.session_active && ctrl.armed.is_none() {
                        set_orb_phase(OrbPhase::Idle, false, false, true);
                        show_orb_window();
                    }
                }
            } else if ctrl.permanent_visible {
                ctrl.permanent_visible = false;
                if !ctrl.session_active && !ctrl.transient_visible {
                    crate::orb_menu::hide();
                    set_orb_phase(OrbPhase::Idle, false, false, false);
                    hide_orb_window();
                }
            }
        });
    });
    cleanup(shutdown);
}

fn forward_left_click_at_cursor() {
    #[cfg(windows)]
    {
        use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
            SendInput,
        };
        let inputs = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                    ..Default::default()
                },
            },
        });
        let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(st) = crate::macos_native::input_state() {
            let _ = crate::macos_native::post_left_click_at(st.x, st.y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_origin_keeps_orb_inside_work_area() {
        let work = PxRect::new(0, 0, 1920, 1040);
        assert_eq!(clamp_fully_inside(-20, -10, 64, work), (0, 0));
        assert_eq!(clamp_fully_inside(2000, 1100, 64, work), (1856, 976));
        assert_eq!(clamp_origin(-200, -200, 64, work), (-48, -48));
        assert_eq!(clamp_origin(2000, 1100, 64, work), (1904, 1024));
        assert_eq!(clamp_origin(500, 300, 64, work), (500, 300));
    }

    #[test]
    fn execution_mode_round_trips_between_app_and_orb() {
        for mode in [ExecutionMode::Custom, ExecutionMode::Local, ExecutionMode::Cloud] {
            assert_eq!(execution_mode_from_orb(execution_mode_to_orb(mode)), mode);
        }
    }

    #[test]
    fn edge_snapped_orb_remains_on_monitor_and_protects_disconnected_monitor() {
        let primary = [PxRect::new(0, 0, 1920, 1080)];
        // 贴靠左/上边缘（留出 16px 可见）仍应判定在显示器内
        assert!(position_is_on_a_monitor(-48, -48, 64, &primary));
        // 少于 16px 可见则离屏
        assert!(!position_is_on_a_monitor(-49, 100, 64, &primary));
        // 断开后的副屏坐标离屏
        assert!(!position_is_on_a_monitor(2500, 300, 64, &primary));
    }

    #[test]
    fn resolve_orb_error_detail_preserves_message_and_falls_back_when_empty() {
        assert_eq!(
            resolve_orb_error_detail(Some("  网络超时，请检查代理  ".into())),
            "网络超时，请检查代理"
        );
        assert_eq!(
            resolve_orb_error_detail(Some("   ".into())),
            "语音处理失败，请查看设置或历史记录"
        );
        assert_eq!(
            resolve_orb_error_detail(None),
            "语音处理失败，请查看设置或历史记录"
        );
    }
}
