//! Windows 原生 Direct2D 悬浮球（常驻悬浮球 + 鼠标手势待命球统一复用 `sayit_overlay_core::orb::Orb`）。
//! 对齐正式版视觉、运行模式微标、实时波形、快捷回车（5 秒窗口）与拖动位置记忆。
use crate::{
    application::{ExecutionMode, MouseGestureOptions, Page, Preferences, orb_extent_dip},
    delivery::{Origin, Target},
    engine::{Event, Stage},
    native_win::host,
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
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
        MONITORINFO, MonitorFromPoint,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::GetCursorPos,
    },
};

const ORB_SUBMIT_ENTER_WINDOW_MS: u64 = 5000;
const ORB_SUBMITTED_FEEDBACK_MS: u64 = 500;
const ORB_FEEDBACK_HIDE_MS: u64 = 1200;
const ORB_FALLBACK_HIDE_MS: u64 = 2400;
const ORB_ERROR_HIDE_MS: u64 = 2500;
const ORB_CANCELLED_HIDE_MS: u64 = 700;
const ORB_ARMED_INITIAL_MS: u64 = 5000;
const ORB_ARMED_LEAVE_DISMISS_MS: u64 = 2000;
const ORB_ARMED_POLL_MS: u64 = 100;
const DEFAULT_MARGIN_DIP: f64 = 24.0;
const CURSOR_OFFSET_DIP: f64 = 12.0;

static MIRRORS: OrbMirrors = OrbMirrors::new();
static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<OrbAction>> = OnceLock::new();

pub(crate) struct OrbWindow;
impl OverlaySpec for OrbWindow {
    const NAME: &'static str = "sayit-nsh-orb";
    const TITLE: &'static str = "说吧！语音输入悬浮球 · 测试版";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    type Command = Command;
    type Action = OrbAction;
    type Model<T: TextEngine + 'static> = Orb;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Orb {
        Orb::new(dpi, look).with_mirrors(&MIRRORS)
    }
    fn dispatch(action: OrbAction) {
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
    session_active: bool,
    session_transient: bool,
    session_target: Option<Target>,
    armed: Option<ArmedGesture>,
    armed_epoch: u64,
    pending_submit: Option<(u64, Target)>,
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
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = 96u32;
    let mut dpi_y = 96u32;
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            let w = info.rcWork;
            let m = info.rcMonitor;
            return (
                PxRect::new(w.left, w.top, w.right - w.left, w.bottom - w.top),
                PxRect::new(m.left, m.top, m.right - m.left, m.bottom - m.top),
                dpi.max(96),
            );
        }
    }
    (
        PxRect::new(0, 0, 1920, 1080),
        PxRect::new(0, 0, 1920, 1080),
        96,
    )
}

pub(crate) fn primary_monitor_metrics() -> (PxRect, PxRect, u32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = 96u32;
    let mut dpi_y = 96u32;
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            let w = info.rcWork;
            let m = info.rcMonitor;
            return (
                PxRect::new(w.left, w.top, w.right - w.left, w.bottom - w.top),
                PxRect::new(m.left, m.top, m.right - m.left, m.bottom - m.top),
                dpi.max(96),
            );
        }
    }
    (
        PxRect::new(0, 0, 1920, 1080),
        PxRect::new(0, 0, 1920, 1080),
        96,
    )
}

pub(crate) fn point_on_any_monitor(x: i32, y: i32) -> bool {
    unsafe { !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_invalid() }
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
    let max_x = (work.right() - size).max(work.x);
    let max_y = (work.bottom() - size).max(work.y);
    (x.clamp(work.x, max_x), y.clamp(work.y, max_y))
}

fn default_permanent_rect(size_percent: i32, saved: Option<(i32, i32)>) -> (i32, i32, i32) {
    if let Some((sx, sy)) = saved
        && point_on_any_monitor(sx, sy)
    {
        let (work, monitor, dpi) = monitor_metrics_at(sx, sy);
        let size = orb_physical_size(size_percent, monitor, dpi);
        let (x, y) = clamp_origin(sx, sy, size, work);
        return (x, y, size);
    }
    let (work, monitor, dpi) = primary_monitor_metrics();
    let size = orb_physical_size(size_percent, monitor, dpi);
    let margin = (DEFAULT_MARGIN_DIP * f64::from(dpi) / 96.0).round() as i32;
    let (x, y) = clamp_origin(work.right() - size - margin, work.bottom() - size - margin, size, work);
    (x, y, size)
}

fn cursor_near_rect((cx, cy): (i32, i32), size_percent: i32) -> (i32, i32, i32) {
    let (work, monitor, dpi) = monitor_metrics_at(cx, cy);
    let size = orb_physical_size(size_percent, monitor, dpi);
    let offset = (CURSOR_OFFSET_DIP * f64::from(dpi) / 96.0).round() as i32;
    let mut x = cx + offset;
    if x + size > work.right() {
        x = cx - size - offset;
    }
    let mut y = cy - size / 2;
    if y < work.y {
        y = work.y;
    } else if y + size > work.bottom() {
        y = work.bottom() - size;
    }
    let (x, y) = clamp_origin(x, y, size, work);
    (x, y, size)
}

fn cursor_over_orb() -> bool {
    let Some((x, y, size)) = MIRRORS.rect() else {
        return false;
    };
    if !MIRRORS.is_visible() {
        return false;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    pt.x >= x && pt.x < x + size && pt.y >= y && pt.y < y + size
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
        ctrl.session_target = None;
        ctrl.armed = None;
        ctrl.pending_submit = None;
        if want_permanent {
            ctrl.permanent_visible = true;
            ctrl.transient_visible = false;
            if !ctrl.configured {
                ensure_configured(&mut ctrl, &prefs, None);
            } else if was_transient {
                // 从手势待命球/临时球回落到常驻球时，按保存坐标或默认右下角归位，避免滞留光标旧位置。
                let (x, y, size) = default_permanent_rect(prefs.orb.size, prefs.orb.position);
                MIRRORS.set_rect(x, y, size);
                host::post_if_started::<OrbWindow>(Command::SetRect { x, y, size });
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
    spawn(async move {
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
    if matches!(origin, Origin::Assistant(_)) {
        return false;
    }
    if origin == Origin::Orb {
        return true;
    }
    let permanent_enabled = s.prefs.with_untracked(|p| p.orb.enabled && !p.needs_setup)
        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG);
    permanent_enabled || CTRL.with(|cell| cell.borrow().transient_visible)
}

pub(crate) fn is_session_active() -> bool {
    CTRL.with(|cell| cell.borrow().session_active)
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
        let transient = !permanent_enabled;
        if !ctrl.configured {
            ensure_configured(&mut ctrl, &prefs, None);
        }
        ctrl.session_active = true;
        ctrl.session_transient = transient;
        ctrl.session_target = target;
        ctrl.wave_peaks = [0.0; 5];
        if transient {
            ctrl.transient_visible = true;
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
) {
    let (was_active, transient, target, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active {
            return (false, false, None, 0);
        }
        ctrl.session_active = false;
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
            if !auto_enter && let Some(submit_target) = target {
                // 对齐正式版：非自动回车时开放 5 秒快捷回车点击窗口。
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
            set_orb_phase(OrbPhase::Cancelled, transient, false, true);
            schedule_settle(s, epoch, ORB_CANCELLED_HIDE_MS);
        }
        Err(_) => {
            set_orb_phase(OrbPhase::Error, transient, false, true);
            schedule_settle(s, epoch, ORB_ERROR_HIDE_MS);
        }
    }
}

pub(crate) fn finish_idle_stopped(s: Studio) {
    let (was_active, transient, epoch) = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        if !ctrl.session_active {
            return (false, false, 0);
        }
        ctrl.session_active = false;
        ctrl.session_target = None;
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        (true, ctrl.session_transient, ctrl.feedback_epoch)
    });
    if !was_active {
        return;
    }
    set_orb_phase(OrbPhase::Cancelled, transient, false, true);
    schedule_settle(s, epoch, ORB_CANCELLED_HIDE_MS);
}

/// 鼠标晃动 / 连续点击处于「显示悬浮球，点击后开始」模式时，在光标附近弹出一颗待命原生 Direct2D 悬浮球。
pub(crate) fn show_transient_armed(
    s: Studio,
    cursor_pos: (i32, i32),
    target: Option<Target>,
    origin: Origin,
    options: MouseGestureOptions,
) {
    if s.preview || s.exiting.get() || s.busy.get_untracked().is_some() {
        return;
    }
    let prefs = s.prefs.get_untracked();
    let rect = cursor_near_rect(cursor_pos, prefs.orb.size);
    let epoch = CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
        ctrl.armed_epoch = ctrl.armed_epoch.wrapping_add(1);
        ctrl.pending_submit = None;
        ensure_configured(&mut ctrl, &prefs, Some(rect));
        ctrl.transient_visible = true;
        ctrl.armed = Some(ArmedGesture {
            target,
            origin,
            options,
        });
        set_orb_phase(OrbPhase::Armed, true, false, true);
        show_orb_window();
        ctrl.armed_epoch
    });
    spawn(async move {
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
    match action {
        OrbAction::DragStarted => {
            crate::orb_menu::hide();
            CTRL.with(|cell| cell.borrow_mut().dragging = true);
        }
        OrbAction::DragFinished => {
            let save_permanent = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.dragging = false;
                ctrl.permanent_visible && !ctrl.transient_visible
            });
            if save_permanent && let Some((x, y, _)) = MIRRORS.rect() {
                s.prefs.update(|p| p.orb.position = Some((x, y)));
            }
        }
        OrbAction::Click(OrbClickAction::Activate) => {
            crate::orb_menu::hide();
            if s.busy.get_untracked().is_some() {
                return;
            }
            let armed = CTRL.with(|cell| cell.borrow_mut().armed.take());
            if let Some(gesture) = armed {
                if let Some(target) = gesture.target {
                    if Target::foreground().is_some_and(|now| now.same_window(target)) {
                        crate::delivery::start_external(s, target, gesture.origin);
                    } else {
                        settle_to_rest(s);
                    }
                    if s.busy.get_untracked().is_none() {
                        settle_to_rest(s);
                    }
                } else {
                    // 无外部注入目标时切回主窗试说，先收起临时待命球，避免滞留 Armed 态。
                    settle_to_rest(s);
                    crate::toggle_dictation(s);
                }
                return;
            }
            if let Some(target) = Target::foreground() {
                crate::delivery::start_external(s, target, Origin::Orb);
                if s.busy.get_untracked().is_none() {
                    set_orb_phase(OrbPhase::Idle, false, false, true);
                }
            } else {
                crate::toggle_dictation(s);
            }
        }
        OrbAction::Click(OrbClickAction::Stop) => {
            if s.busy.get_untracked() == Some((Page::Dictation, Activity::Mic)) {
                s.stop();
            }
        }
        OrbAction::Click(OrbClickAction::Submit) => {
            let pending = CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                let target = ctrl.pending_submit.take().map(|(_, t)| t);
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                (target, ctrl.session_transient, ctrl.feedback_epoch)
            });
            let (Some(target), transient, epoch) = pending else {
                return;
            };
            set_orb_phase(OrbPhase::Submitting, transient, false, false);
            spawn(async move {
                let res = nsh_core::element::blocking(move || crate::delivery::submit_enter(target))
                    .await
                    .unwrap_or_else(|_| Err("回车发送线程异常退出".into()));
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
                        set_orb_phase(OrbPhase::Submitted, transient, false, false);
                        schedule_settle(s, epoch, ORB_SUBMITTED_FEEDBACK_MS);
                    }
                    Err(_) => {
                        set_orb_phase(OrbPhase::Error, transient, false, true);
                        schedule_settle(s, epoch, ORB_ERROR_HIDE_MS);
                    }
                }
            });
        }
        OrbAction::Click(OrbClickAction::ShowError) => {
            CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
            });
            settle_to_rest(s);
            crate::studio_window(s);
        }
        OrbAction::Context(OrbContextAction::Cancel) => {
            if matches!(
                s.busy.get_untracked(),
                Some((Page::Dictation, Activity::Mic | Activity::Processing))
            ) {
                s.cancel_active();
            }
        }
        OrbAction::Context(OrbContextAction::DismissError | OrbContextAction::DismissSubmit) => {
            CTRL.with(|cell| {
                let mut ctrl = cell.borrow_mut();
                ctrl.feedback_epoch = ctrl.feedback_epoch.wrapping_add(1);
                ctrl.pending_submit = None;
            });
            settle_to_rest(s);
        }
        OrbAction::Context(OrbContextAction::Menu) => {
            crate::orb_menu::open(s);
        }
    }
}

pub(crate) fn shutdown() {
    crate::orb_menu::hide();
    CTRL.with(|cell| {
        let mut ctrl = cell.borrow_mut();
        ctrl.session_active = false;
        ctrl.armed = None;
        ctrl.pending_submit = None;
        ctrl.permanent_visible = false;
        ctrl.transient_visible = false;
    });
    hide_orb_window();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_origin_keeps_orb_inside_work_area() {
        let work = PxRect::new(0, 0, 1920, 1040);
        assert_eq!(clamp_origin(-20, -10, 64, work), (0, 0));
        assert_eq!(clamp_origin(2000, 1100, 64, work), (1856, 976));
        assert_eq!(clamp_origin(500, 300, 64, work), (500, 300));
    }

    #[test]
    fn execution_mode_round_trips_between_app_and_orb() {
        for mode in [ExecutionMode::Custom, ExecutionMode::Local, ExecutionMode::Cloud] {
            assert_eq!(execution_mode_from_orb(execution_mode_to_orb(mode)), mode);
        }
    }
}
