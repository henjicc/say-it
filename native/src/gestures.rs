use super::*;
#[cfg(any(windows, target_os = "macos"))]
use crate::delivery::{Origin, Target};
pub use crate::application::MouseGestureOptions as Options;
#[cfg(any(windows, target_os = "macos"))]
use std::{
    collections::VecDeque,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const MIN_MOUSE_RAPID_CLICK_COUNT: u8 = 3;
pub const MAX_MOUSE_RAPID_CLICK_COUNT: u8 = 10;
pub const MODES: [&str; 2] = ["显示悬浮球，点击后开始", "直接开始或停止"];

#[cfg(any(windows, target_os = "macos"))]
mod runtime {
    use super::*;
    include!("../../src-tauri/src/desktop/mouse_gesture/recognition.rs");
    #[cfg(windows)]
    #[path = "../../../../src-tauri/src/desktop/mouse_gesture/windows.rs"]
    mod platform;
    #[cfg(target_os = "macos")]
    mod platform {
        use std::ffi::c_void;
        use std::sync::{Mutex, OnceLock};

        type Callback = fn(f64, f64, bool, bool, bool, u8, bool);
        static CALLBACK: OnceLock<Callback> = OnceLock::new();
        static HANDLE: Mutex<Option<usize>> = Mutex::new(None);

        unsafe extern "C" fn receive(
            _context: *mut c_void,
            x: f64,
            y: f64,
            button_down: bool,
            left_pressed: bool,
            left_released: bool,
            click_count: u8,
        ) {
            if let Some(callback) = CALLBACK.get() {
                // 不在 CGEventTap 回调线程调用 cursor_is_ibeam（内部会 dispatch_sync 到主队列），改由工作线程探测及超时回退处理。
                callback(x, y, button_down, left_pressed, left_released, click_count, false);
            }
        }

        pub(super) fn start(callback: Callback) -> Result<(), String> {
            let _ = CALLBACK.set(callback);
            let handle = crate::macos_native::start_mouse_monitor(receive)?;
            *HANDLE.lock().map_err(|_| "macOS 鼠标监听状态锁失败")? = Some(handle);
            Ok(())
        }

        pub(super) fn stop() {
            if let Ok(mut handle) = HANDLE.lock()
                && let Some(handle) = handle.take()
            {
                crate::macos_native::stop_mouse_monitor(handle);
            }
        }

        pub(super) fn ensure_enabled() -> Result<(), String> {
            let handle = HANDLE
                .lock()
                .map_err(|_| "macOS 鼠标监听状态锁失败")?
                .ok_or_else(|| "macOS 全局鼠标监听未启动".to_string())?;
            crate::macos_native::ensure_mouse_monitor_enabled(handle)
        }
    }

enum Event {
    Sample(PointerSample),
    Configure(Options),
    Reset,
}

pub(crate) fn resume_detection() {
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Event::Reset);
    }
    let _ = platform::ensure_enabled();
}

static SHAKE_ENABLED: AtomicBool = AtomicBool::new(false);
static SENDER: OnceLock<mpsc::Sender<Event>> = OnceLock::new();

fn receive(
    x: f64,
    y: f64,
    button_down: bool,
    left_pressed: bool,
    left_released: bool,
    native_click_count: u8,
    cursor_is_ibeam: bool,
) {
    let at = Instant::now();
    if !button_down && !left_pressed && !left_released {
        thread_local! {static LAST:std::cell::Cell<Option<Instant>>=const{std::cell::Cell::new(None)};}
        if LAST
            .get()
            .is_some_and(|previous| at.duration_since(previous) < Duration::from_millis(8))
        {
            return;
        }
        LAST.set(Some(at));
    }
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Event::Sample(PointerSample {
            x,
            y,
            at,
            button_down,
            left_pressed,
            left_released,
            native_click_count,
            cursor_is_ibeam,
        }));
    }
}

struct Trigger {
    position: (i32, i32),
    options: Options,
    origin: Origin,
    target: Option<Target>,
    cursor_is_ibeam: bool,
    at: Instant,
}

fn rapid_click_timeout_fallback(cursor_is_ibeam: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        cursor_is_ibeam || crate::macos_native::cursor_is_ibeam()
    }
    #[cfg(not(target_os = "macos"))]
    {
        cursor_is_ibeam
    }
}

async fn accepts_rapid_click_async(
    target: Target,
    position: (i32, i32),
    cursor_is_ibeam: bool,
) -> bool {
    static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
        }
    }
    if IN_FLIGHT.fetch_add(1, Ordering::AcqRel) >= 2 {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
        return nsh_core::element::blocking(move || rapid_click_timeout_fallback(cursor_is_ibeam))
            .await
            .unwrap_or(cursor_is_ibeam);
    }
    let task = nsh_core::element::blocking(move || {
        let _guard = Guard;
        target.accepts_rapid_click_input(position, cursor_is_ibeam)
    });
    match tokio::time::timeout(Duration::from_millis(250), task).await {
        Ok(Ok(accepted)) => accepted,
        _ => nsh_core::element::blocking(move || rapid_click_timeout_fallback(cursor_is_ibeam))
            .await
            .unwrap_or(cursor_is_ibeam),
    }
}

fn recognize(rx: mpsc::Receiver<Event>, tx: tokio::sync::mpsc::UnboundedSender<Trigger>) {
    let mut shake = GestureRecognizer::default();
    let mut rapid = RapidClickRecognizer::default();
    let mut options = Options::default();
    loop {
        let event = match shake.next_tick() {
            None => match rx.recv() {
                Ok(v) => Some(v),
                Err(_) => break,
            },
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
        };
        let (origin, position, cursor_is_ibeam) = match event {
            Some(Event::Configure(next)) => {
                shake.reset_all();
                rapid.reset_all();
                options = next;
                continue;
            }
            Some(Event::Reset) => {
                shake.reset_all();
                rapid.reset_all();
                continue;
            }
            Some(Event::Sample(sample)) => {
                if options.shake {
                    shake.push(sample)
                }
                if !options.rapid {
                    continue;
                }
                let Some(click) = rapid.push(sample, options.count) else {
                    continue;
                };
                shake.reset_all();
                (Origin::Rapid, click.position, click.cursor_is_ibeam)
            }
            None => {
                let Some(point) = shake.tick(Instant::now(), options.sensitivity) else {
                    continue;
                };
                (Origin::Shake, point, false)
            }
        };
        let at = Instant::now();
        let target = Target::foreground();
        if tx
            .send(Trigger {
                origin,
                position,
                target,
                cursor_is_ibeam,
                options,
                at,
            })
            .is_err()
        {
            break;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MonitorState {
    Idle,
    Active,
    Stop,
}

fn update_monitor_state(tx: &tokio::sync::watch::Sender<MonitorState>, next: MonitorState) {
    let _ = tx.send_if_modified(|current| {
        if *current == next {
            false
        } else {
            *current = next;
            true
        }
    });
}

pub fn bind(s: Studio) {
    if s.preview {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let tx_mon = tx.clone();
    let (mon_tx, mut mon_rx) = tokio::sync::watch::channel(MonitorState::Idle);
    let mon_tx_effect = mon_tx.clone();
    let running = stored(false);
    effect(move || {
        let _ = s.recheck.get();
        let next = if s.prefs.with(|p| p.needs_setup) {
            Options::default()
        } else {
            s.prefs.with(|p| p.mouse_gesture)
        };
        let desired_monitor = if next.active() {
            MonitorState::Active
        } else {
            MonitorState::Idle
        };
        if !next.active() && !running.get() {
            s.gesture_error.set(None);
            update_monitor_state(&mon_tx_effect, MonitorState::Idle);
            return;
        }
        let error_on_rapid = next.rapid && !next.shake;
        if let Err(e) = configure(next, running.get(), tx.clone()) {
            s.gesture_error.set(Some((error_on_rapid, e.clone())));
            s.message.set(format!("鼠标手势不可用：{e}"));
            if running.get() {
                platform::stop()
            }
            running.replace(false);
            update_monitor_state(&mon_tx_effect, desired_monitor);
            return;
        }
        s.gesture_error.set(None);
        running.replace(next.active());
        update_monitor_state(&mon_tx_effect, desired_monitor);
    });
    cleanup(move || {
        update_monitor_state(&mon_tx, MonitorState::Stop);
        if running.get() {
            platform::stop()
        }
    });
    spawn(async move {
        loop {
            if s.exiting.get() {
                break;
            }
            let state = *mon_rx.borrow_and_update();
            match state {
                MonitorState::Stop => break,
                MonitorState::Idle => {
                    if mon_rx.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                MonitorState::Active => {}
            }
            tokio::select! {
                _ = timer(Duration::from_secs(1)) => {}
                changed = mon_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    continue;
                }
            }
            if s.exiting.get() || *mon_rx.borrow() != MonitorState::Active {
                continue;
            }
            let want = s.prefs.with_untracked(|p| {
                if p.needs_setup {
                    Options::default()
                } else {
                    p.mouse_gesture
                }
            });
            let mut is_running = running.get();
            let poll = poll_monitor_tick(
                &mut is_running,
                want.active(),
                platform::ensure_enabled,
                platform::stop,
                || configure(want, false, tx_mon.clone()),
            );
            running.replace(is_running);
            match poll {
                PollOutcome::Healthy => {
                    if s.gesture_error.with_untracked(Option::is_some) {
                        let _ = s.gesture_error.try_set(None);
                    }
                }
                PollOutcome::Recovered => {
                    let _ = s.gesture_error.try_set(None);
                }
                PollOutcome::Failed(e) => {
                    let on_rapid = s
                        .prefs
                        .with_untracked(|p| p.mouse_gesture.rapid && !p.mouse_gesture.shake);
                    let _ = s.gesture_error.try_set(Some((on_rapid, e)));
                }
                PollOutcome::Idle => {}
            }
        }
    });
    spawn(async move {
        while let Some(trigger) = rx.recv().await {
            handle(s, trigger).await
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PollOutcome {
    Healthy,
    Recovered,
    Failed(String),
    Idle,
}

pub(super) fn poll_monitor_tick(
    running: &mut bool,
    want_active: bool,
    ensure: impl FnOnce() -> Result<(), String>,
    stop: impl FnOnce(),
    restart: impl FnOnce() -> Result<(), String>,
) -> PollOutcome {
    if *running {
        match ensure() {
            Ok(()) => PollOutcome::Healthy,
            Err(e) => {
                // EventTap/钩子失效时必须先停止并清除运行标记，下一轮轮询才能在重获权限后自动重建。
                stop();
                *running = false;
                PollOutcome::Failed(e)
            }
        }
    } else if want_active {
        match restart() {
            Ok(()) => {
                *running = true;
                PollOutcome::Recovered
            }
            Err(e) => PollOutcome::Failed(e),
        }
    } else {
        PollOutcome::Idle
    }
}

pub(super) fn resolve_gesture_target(
    inline_trial: bool,
    event_target: Option<Target>,
    current_fg: Option<Target>,
) -> Option<Option<Target>> {
    if inline_trial {
        return Some(None);
    }
    match event_target {
        Some(v) => current_fg.is_some_and(|now| now.same_window(v)).then_some(Some(v)),
        // 桌面空白处或无外部前景窗口时仍允许手势触发，以空目标走剪贴板兜底。
        None => Some(Some(Target::empty())),
    }
}

fn configure(
    next: Options,
    running: bool,
    tx: tokio::sync::mpsc::UnboundedSender<Trigger>,
) -> Result<(), String> {
    if SENDER.get().is_none() {
        let (events, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("sayit-gestures".into())
            .spawn(move || recognize(rx, tx))
            .map_err(|e| e.to_string())?;
        SENDER.set(events).map_err(|_| "手势监听重复启动")?;
    }
    SHAKE_ENABLED.store(next.shake, Ordering::Release);
    SENDER
        .get()
        .expect("手势通道")
        .send(Event::Configure(next))
        .map_err(|_| "手势识别已退出")?;
    if !next.active() {
        platform::stop()
    } else if !running {
        platform::start(receive)?
    } else {
        platform::ensure_enabled()?
    }
    Ok(())
}

async fn handle(s: Studio, event: Trigger) {
    if s.exiting.get()
        || event.options != s.prefs.with_untracked(|p| p.mouse_gesture)
        || event.at.elapsed() > Duration::from_millis(600)
        || s.recording_key.get_untracked().is_some()
        || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
        || s.prefs.with_untracked(|p| p.needs_setup)
    {
        return;
    }
    if event.origin == Origin::Rapid && crate::orb::cursor_over_orb() {
        return;
    }
    if crate::orb::is_armed() && crate::orb::cursor_over_orb() {
        return;
    }
    #[cfg(target_os = "macos")]
    let orb_pos = crate::overlay_host::quartz_to_desktop_px(
        event.position.0 as f64,
        event.position.1 as f64,
    );
    #[cfg(windows)]
    let orb_pos = event.position;
    if let Some((Page::Dictation, activity)) = s.busy.get_untracked() {
        if event.options.direct
            && activity == Activity::Mic
            && s.output.get_untracked().map_or_else(
                || {
                    delivery::local_window()
                        && s.page.get_untracked() == Page::Dictation
                        && s.layout.get_untracked() != crate::application::Layout::Pro
                        && s.trying.get_untracked()
                },
                |(_, origin)| matches!(origin, Origin::Shake | Origin::Rapid),
            )
        {
            s.stop();
        }
        // 听写录音（确认模式）或任意处理阶段静默忽略手势，避免临时悬浮球覆盖当前状态。
        return;
    }
    let inline_trial = event
        .target
        .map_or_else(delivery::local_window, Target::is_own_process)
        && s.page.get_untracked() == Page::Dictation
        && s.layout.get_untracked() != crate::application::Layout::Pro
        && s.trying.get_untracked()
        && s.modal.get_untracked().is_none();
    if event.origin == Origin::Rapid && event.options.input_only && !inline_trial {
        let probe_target = event.target.unwrap_or(Target::empty());
        let accepted = if event.target.is_some() || cfg!(target_os = "macos") {
            accepts_rapid_click_async(probe_target, event.position, event.cursor_is_ibeam).await
        } else {
            false
        };
        if !accepted {
            return;
        }
        if s.exiting.get()
            || event.options != s.prefs.with_untracked(|p| p.mouse_gesture)
            || s.recording_key.get_untracked().is_some()
            || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
            || s.prefs.with_untracked(|p| p.needs_setup)
            || matches!(s.busy.get_untracked(), Some((Page::Dictation, _)))
        {
            return;
        }
    }
    if s.audio_busy_untracked() && !s.is_dev_smart_test_untracked() {
        // 其他音频任务（实时字幕/会议录音/同传/助手语音/音频调校等）占用期间，无论常驻球是否开启，都在光标旁弹出临时忙碌球提示。
        crate::developer::native_preview::stop_all(s);
        crate::orb::show_busy_at(s, orb_pos);
        return;
    }
    let Some(target) = resolve_gesture_target(inline_trial, event.target, Target::foreground())
    else {
        return;
    };
    let start = move || {
        if let Some(target) = target {
            delivery::start_external(s, target, event.origin)
        } else {
            s.start(Page::Dictation, engine::Source::Live)
        }
    };
    if event.options.direct {
        if target.is_some() {
            crate::developer::native_preview::stop_all(s);
            crate::orb::prepare_transient_direct(
                s,
                orb_pos,
                target,
                event.origin,
                event.options,
            );
        }
        start();
        if target.is_some() && !crate::orb::is_session_active() {
            crate::orb::dismiss_transient_if_idle(s);
        }
        return;
    }
    crate::developer::native_preview::stop_all(s);
    crate::orb::show_transient_armed(s, orb_pos, target, event.origin, event.options);
}
}

#[cfg(any(windows, target_os = "macos"))]
pub use runtime::bind;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use runtime::resume_detection;
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn resume_detection() {}

pub fn controls(s: Studio, pro: bool) -> View {
    use picker::{Picker, dropdown};
    let err_banner = move |want_rapid: bool| {
        dynamic(move || {
            let Some((on_rapid, err)) = s.gesture_error.get() else {
                return view().into_element();
            };
            if on_rapid != want_rapid {
                return view().into_element();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = s.recheck.get();
                let missing_input = !crate::onboarding::mac_perm::input_monitoring_granted();
                let missing_ax = !crate::onboarding::mac_perm::accessibility_granted();
                if missing_input || missing_ax {
                    let open_input = missing_input && (err.contains("输入监控") || !missing_ax);
                    return view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .pb(px(6.))
                        .child(
                            line(format!("鼠标手势暂不可用：{err}"), 12., theme().err)
                                .flex_1()
                                .min_w(px(0.)),
                        )
                        .child(
                            secondary("打开系统设置", move || {
                                use crate::onboarding::mac_perm::{
                                    MacPermKind, spawn_grant_permission,
                                };
                                spawn_grant_permission(
                                    s,
                                    if open_input {
                                        MacPermKind::InputMonitoring
                                    } else {
                                        MacPermKind::Accessibility
                                    },
                                );
                            })
                            .h(px(26.))
                            .px(px(10.))
                            .flex_none(),
                        )
                        .into_element();
                }
            }
            line(format!("鼠标手势暂不可用：{err}"), 12., theme().err)
                .pb(px(6.))
                .into_element()
        })
    };
    view()
        .child(
            toggle(
                "晃动鼠标唤出",
                move || s.prefs.with(|p| p.mouse_gesture.shake),
                move || s.prefs.update(|p| p.mouse_gesture.shake = !p.mouse_gesture.shake),
            )
            .tooltip(tip(
                "快速左右晃动鼠标，在光标旁唤出悬浮球或直接开始说话。",
            )),
        )
        .child(err_banner(false))
        .child(when(
            move || s.prefs.with(|p| p.mouse_gesture.shake),
            move || {
                panels::slider(
                    "晃动灵敏度",
                    (0, 100, 5),
                    50,
                    move || s.prefs.with(|p| p.mouse_gesture.sensitivity as i32),
                    move |n| s.prefs.update(|p| p.mouse_gesture.sensitivity = n.clamp(0, 100) as u8),
                    1,
                    |v| format!("{v}%"),
                )
                .tooltip(tip("数值越低越不容易误触发。"))
            },
        ))
        .child(
            row(
                "左键快速连击",
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(when(
                        move || s.prefs.with(|p| p.mouse_gesture.rapid),
                        move || dropdown(s, Picker::ClickCount),
                    ))
                    .child(switch(
                        "左键快速连击",
                        move || s.prefs.with(|p| p.mouse_gesture.rapid),
                        move || s.prefs.update(|p| p.mouse_gesture.rapid = !p.mouse_gesture.rapid),
                    )),
            )
            .tooltip(tip(
                "连续快速点击鼠标左键，在光标旁唤出悬浮球或直接开始说话。",
            )),
        )
        .child(err_banner(true))
        .child(when(
            move || s.prefs.with(|p| p.mouse_gesture.rapid),
            move || {
                toggle(
                    "仅在输入框内触发",
                    move || s.prefs.with(|p| p.mouse_gesture.input_only),
                    move || {
                        s.prefs
                            .update(|p| p.mouse_gesture.input_only = !p.mouse_gesture.input_only)
                    },
                )
                .tooltip(tip("只在可确认的非密码输入框内连击时生效，避免误触发。"))
            },
        ))
        .child(when(
            move || s.prefs.with(|p| p.mouse_gesture.active()),
            move || {
                if pro {
                    dropdown(s, Picker::GestureMode)
                } else {
                    row(
                        "唤出后",
                        segments(
                            &["弹出悬浮球", "直接开始"],
                            move || s.prefs.with(|p| p.mouse_gesture.direct as usize),
                            move |i| s.prefs.update(|p| p.mouse_gesture.direct = i == 1),
                        )
                        .w(px(188.)),
                    )
                }
            },
        ))
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::runtime::{PollOutcome, poll_monitor_tick, resolve_gesture_target};
    use crate::delivery::Target;

    #[test]
    fn gesture_target_allows_empty_desktop_and_rejects_stale_window() {
        // 桌面空白处 / 无外部前景窗口时返回空目标走剪贴板兜底
        assert_eq!(
            resolve_gesture_target(false, None, None),
            Some(Some(Target::empty()))
        );
        // 内联试听区走 None
        assert_eq!(resolve_gesture_target(true, None, None), Some(None));
        // 外部目标窗口已失焦时拒绝触发
        let t = Target::empty();
        assert_eq!(resolve_gesture_target(false, Some(t), None), None);
    }

    #[test]
    fn monitor_poll_stops_failed_tap_and_recovers_after_permission_restored() {
        let mut running = true;
        let mut stopped = 0usize;
        let mut restarted = 0usize;

        // 权限撤销导致 ensure_enabled 失败：必须停止旧监听并清 running
        let first = poll_monitor_tick(
            &mut running,
            true,
            || Err("未授予输入监控权限".into()),
            || stopped += 1,
            || Ok(()),
        );
        assert_eq!(first, PollOutcome::Failed("未授予输入监控权限".into()));
        assert!(!running);
        assert_eq!(stopped, 1);

        // 尚未重授权限时，轮询尝试重建仍保持未运行
        let second = poll_monitor_tick(
            &mut running,
            true,
            || Ok(()),
            || stopped += 1,
            || {
                restarted += 1;
                Err("仍无权限".into())
            },
        );
        assert_eq!(second, PollOutcome::Failed("仍无权限".into()));
        assert!(!running);
        assert_eq!(restarted, 1);

        // 权限重新授予后，下一轮 1 秒轮询自动重建恢复
        let third = poll_monitor_tick(
            &mut running,
            true,
            || Ok(()),
            || stopped += 1,
            || {
                restarted += 1;
                Ok(())
            },
        );
        assert_eq!(third, PollOutcome::Recovered);
        assert!(running);
        assert_eq!(restarted, 2);
    }
}
