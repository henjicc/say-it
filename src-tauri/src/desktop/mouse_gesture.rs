use crate::prelude::*;
use crate::state::{
    MouseGestureMode, MouseGestureSettings, RuntimeState, MAX_MOUSE_RAPID_CLICK_COUNT,
    MIN_MOUSE_RAPID_CLICK_COUNT,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::OnceLock;

const MONITOR_HEALTH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MouseGestureSnapshot {
    pub(crate) enabled: bool,
    pub(crate) mode: MouseGestureMode,
    pub(crate) sensitivity: u8,
    pub(crate) rapid_click_enabled: bool,
    pub(crate) rapid_click_count: u8,
    pub(crate) rapid_click_input_only: bool,
    pub(crate) available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

include!("mouse_gesture/recognition.rs");

enum MonitorEvent {
    Pointer(PointerSample),
    Changed,
}

static EVENT_SENDER: OnceLock<Sender<MonitorEvent>> = OnceLock::new();
static MONITOR_STARTED: AtomicBool = AtomicBool::new(false);
static SHAKE_ENABLED: AtomicBool = AtomicBool::new(false);
static SETTINGS_DIRTY: AtomicBool = AtomicBool::new(true);
static BUTTON_DOWN: AtomicBool = AtomicBool::new(false);
static MONITOR_STARTED_AT: OnceLock<Instant> = OnceLock::new();
static LAST_SAMPLE_US: AtomicU64 = AtomicU64::new(0);
static RESET_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn reset_detection() {
    RESET_GENERATION.fetch_add(1, Ordering::AcqRel);
    notify_monitor_changed();
}

fn notify_monitor_changed() {
    SETTINGS_DIRTY.store(true, Ordering::Release);
    if let Some(sender) = EVENT_SENDER.get() {
        let _ = sender.send(MonitorEvent::Changed);
    }
}

fn apply_monitor_health(app: &tauri::AppHandle, health: Result<(), String>) {
    app.state::<RuntimeState>()
        .mouse_gesture_runtime
        .listening
        .store(health.is_ok(), Ordering::Release);
    if let Ok(mut error) = app
        .state::<RuntimeState>()
        .mouse_gesture_runtime
        .error
        .lock()
    {
        *error = health.err();
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn refresh_after_permission_change(app: &tauri::AppHandle) {
    let monitoring = app
        .state::<RuntimeState>()
        .mouse_gesture
        .lock()
        .map(|settings| settings.monitoring_enabled())
        .unwrap_or(false);
    if !monitoring {
        return;
    }
    let listening = app
        .state::<RuntimeState>()
        .mouse_gesture_runtime
        .listening
        .load(Ordering::Acquire);
    if MONITOR_STARTED.load(Ordering::Acquire) && listening && platform::ensure_enabled().is_ok() {
        return;
    }
    if MONITOR_STARTED.swap(false, Ordering::AcqRel) {
        platform::stop();
    }
    if let Err(error) = set_monitor_enabled(app, true) {
        crate::dlog!("[mouse-gesture] 授权后恢复全局鼠标监听失败: {error}");
    }
}

pub(crate) fn resume_detection(app: &tauri::AppHandle) {
    reset_detection();
    let monitoring = app
        .state::<RuntimeState>()
        .mouse_gesture
        .lock()
        .map(|settings| settings.monitoring_enabled())
        .unwrap_or(false);
    if monitoring && MONITOR_STARTED.load(Ordering::Acquire) {
        apply_monitor_health(app, platform::ensure_enabled());
    }
}

fn send_pointer_sample(
    x: f64,
    y: f64,
    button_down: bool,
    left_pressed: bool,
    left_released: bool,
    native_click_count: u8,
    cursor_is_ibeam: bool,
) {
    BUTTON_DOWN.store(button_down, Ordering::Release);
    let started = MONITOR_STARTED_AT.get_or_init(Instant::now);
    let now_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
    if !button_down && !left_pressed && !left_released {
        let previous = LAST_SAMPLE_US.load(Ordering::Relaxed);
        if now_us.saturating_sub(previous) < 8_000 {
            return;
        }
        LAST_SAMPLE_US.store(now_us, Ordering::Relaxed);
    }
    if let Some(sender) = EVENT_SENDER.get() {
        let _ = sender.send(MonitorEvent::Pointer(PointerSample {
            x,
            y,
            at: Instant::now(),
            button_down,
            left_pressed,
            left_released,
            native_click_count,
            cursor_is_ibeam,
        }));
    }
}

fn wait_for_monitor_event(
    receiver: &Receiver<MonitorEvent>,
    deadline: Option<Instant>,
) -> Result<Option<PointerSample>, ()> {
    let event = match deadline {
        Some(deadline) => {
            match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) => event,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Ok(None),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(()),
            }
        }
        None => receiver.recv().map_err(|_| ())?,
    };
    Ok(match event {
        MonitorEvent::Pointer(sample) => Some(sample),
        MonitorEvent::Changed => None,
    })
}

fn monitor_deadline(
    enabled: bool,
    recognizer: &GestureRecognizer,
    health_check: Instant,
) -> Option<Instant> {
    enabled.then(|| {
        recognizer
            .next_tick()
            .map_or(health_check, |dwell| dwell.min(health_check))
    })
}

#[cfg(test)]
mod scheduling_tests;

fn run_recognizer(app: tauri::AppHandle, receiver: Receiver<MonitorEvent>) {
    let mut recognizer = GestureRecognizer::default();
    let mut rapid_clicks = RapidClickRecognizer::default();
    let mut reset_generation = RESET_GENERATION.load(Ordering::Acquire);
    let mut next_health_check = Instant::now() + MONITOR_HEALTH_INTERVAL;
    let mut settings = app
        .state::<RuntimeState>()
        .mouse_gesture
        .lock()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    loop {
        let monitoring =
            settings.monitoring_enabled() && MONITOR_STARTED.load(Ordering::Acquire);
        // 关闭时只等配置通知；启用时等鼠标事件、实际停顿期限或监听健康检查。
        let Ok(sample) = wait_for_monitor_event(
            &receiver,
            monitor_deadline(monitoring, &recognizer, next_health_check),
        ) else {
            break;
        };
        let requested_reset = RESET_GENERATION.load(Ordering::Acquire);
        if requested_reset != reset_generation {
            recognizer.reset_all();
            rapid_clicks.reset_all();
            reset_generation = requested_reset;
        }
        if SETTINGS_DIRTY.swap(false, Ordering::AcqRel) {
            settings = app
                .state::<RuntimeState>()
                .mouse_gesture
                .lock()
                .map(|settings| settings.clone())
                .unwrap_or_default();
            SHAKE_ENABLED.store(settings.enabled, Ordering::Release);
        }
        if !settings.monitoring_enabled() || !MONITOR_STARTED.load(Ordering::Acquire) {
            recognizer.reset_all();
            rapid_clicks.reset_all();
            continue;
        }
        if settings.enabled {
            if let Some(sample) = sample {
                recognizer.push(sample);
            }
        } else {
            recognizer.reset_all();
        }
        if Instant::now() >= next_health_check {
            next_health_check = Instant::now() + MONITOR_HEALTH_INTERVAL;
            apply_monitor_health(&app, platform::ensure_enabled());
        }
        if let Some(trigger) = sample.and_then(|sample| {
            settings
                .rapid_click_enabled
                .then(|| rapid_clicks.push(sample, settings.rapid_click_count))
                .flatten()
        }) {
            if !crate::desktop::floating_orb::is_cursor_over_floating_orb(&app) {
                crate::desktop::floating_orb::request_mouse_gesture(
                    app.clone(),
                    trigger.position,
                    settings.mode,
                    crate::desktop::floating_orb::MouseGestureTrigger::RapidClick {
                        input_only: settings.rapid_click_input_only,
                        cursor_is_ibeam: trigger.cursor_is_ibeam,
                    },
                );
            }
            recognizer.reset();
            continue;
        }
        if !settings.rapid_click_enabled {
            rapid_clicks.reset();
        }
        if !settings.enabled {
            continue;
        }
        if BUTTON_DOWN.load(Ordering::Acquire) {
            recognizer.reset();
            continue;
        }
        if let Some(position) = recognizer.tick(Instant::now(), settings.sensitivity) {
            crate::desktop::floating_orb::request_mouse_gesture(
                app.clone(),
                position,
                settings.mode,
                crate::desktop::floating_orb::MouseGestureTrigger::Shake,
            );
        }
    }
}

pub(crate) fn snapshot(state: &RuntimeState) -> Result<MouseGestureSnapshot, String> {
    let settings = state
        .mouse_gesture
        .lock()
        .map_err(|_| "鼠标手势配置锁失败".to_string())?
        .clone()
        .normalized();
    let error = state
        .mouse_gesture_runtime
        .error
        .lock()
        .map_err(|_| "鼠标手势状态锁失败".to_string())?
        .clone();
    Ok(MouseGestureSnapshot {
        enabled: settings.enabled,
        mode: settings.mode,
        sensitivity: settings.sensitivity,
        rapid_click_enabled: settings.rapid_click_enabled,
        rapid_click_count: settings.rapid_click_count,
        rapid_click_input_only: settings.rapid_click_input_only,
        available: state
            .mouse_gesture_runtime
            .listening
            .load(Ordering::Acquire),
        error,
    })
}

fn ensure_recognizer_started(app: &tauri::AppHandle) {
    EVENT_SENDER.get_or_init(|| {
        let (sender, receiver) = channel();
        let worker_app = app.clone();
        let _ = std::thread::Builder::new()
            .name("mouse-gesture".into())
            .spawn(move || run_recognizer(worker_app, receiver));
        sender
    });
}

pub(crate) fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    let settings = app
        .state::<RuntimeState>()
        .mouse_gesture
        .lock()
        .map_err(|_| "鼠标手势配置锁失败".to_string())?
        .clone();
    SHAKE_ENABLED.store(settings.enabled, Ordering::Release);
    if settings.monitoring_enabled() {
        set_monitor_enabled(app, true)?;
    }
    Ok(())
}

fn set_monitor_enabled(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    BUTTON_DOWN.store(false, Ordering::Release);
    if enabled {
        ensure_recognizer_started(app);
    }
    if enabled && !MONITOR_STARTED.swap(true, Ordering::AcqRel) {
        if let Err(error) = platform::start(send_pointer_sample) {
            MONITOR_STARTED.store(false, Ordering::Release);
            app.state::<RuntimeState>()
                .mouse_gesture_runtime
                .listening
                .store(false, Ordering::Release);
            if let Ok(mut current) = app
                .state::<RuntimeState>()
                .mouse_gesture_runtime
                .error
                .lock()
            {
                *current = Some(error.clone());
            }
            notify_monitor_changed();
            return Err(error);
        }
    } else if !enabled && MONITOR_STARTED.swap(false, Ordering::AcqRel) {
        platform::stop();
    }
    app.state::<RuntimeState>()
        .mouse_gesture_runtime
        .listening
        .store(
            enabled && MONITOR_STARTED.load(Ordering::Acquire),
            Ordering::Release,
        );
    if let Ok(mut error) = app
        .state::<RuntimeState>()
        .mouse_gesture_runtime
        .error
        .lock()
    {
        *error = None;
    }
    notify_monitor_changed();
    Ok(())
}

#[tauri::command]
pub(crate) fn set_mouse_gesture_settings(
    app: tauri::AppHandle,
    enabled: bool,
    mode: MouseGestureMode,
    sensitivity: u8,
    rapid_click_enabled: bool,
    rapid_click_count: u8,
    rapid_click_input_only: bool,
) -> Result<MouseGestureSnapshot, String> {
    let next = MouseGestureSettings {
        enabled,
        mode,
        sensitivity: sensitivity.min(100),
        rapid_click_enabled,
        rapid_click_count,
        rapid_click_input_only,
    }
    .normalized();
    set_monitor_enabled(&app, next.monitoring_enabled())?;
    let state = app.state::<RuntimeState>();
    let previous = state
        .mouse_gesture
        .lock()
        .map_err(|_| "鼠标手势配置锁失败".to_string())?
        .clone();
    {
        let mut settings = state
            .mouse_gesture
            .lock()
            .map_err(|_| "鼠标手势配置锁失败".to_string())?;
        *settings = next;
    }
    SHAKE_ENABLED.store(enabled, Ordering::Release);
    notify_monitor_changed();
    if let Err(error) = crate::persistence::save_persisted_state(&app, &state) {
        if let Ok(mut settings) = state.mouse_gesture.lock() {
            *settings = previous.clone();
        }
        let _ = set_monitor_enabled(&app, previous.monitoring_enabled());
        return Err(error);
    }
    crate::application::contract::next_revision(&state.snapshot_revision);
    snapshot(&state)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::Mutex;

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
        if let Ok(mut handle) = HANDLE.lock() {
            if let Some(handle) = handle.take() {
                crate::macos_native::stop_mouse_monitor(handle);
            }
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

#[cfg(windows)]
#[path = "mouse_gesture/windows.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    type Callback = fn(f64, f64, bool, bool, bool, u8, bool);
    pub(super) fn start(_callback: Callback) -> Result<(), String> {
        Err("当前平台不支持鼠标手势".into())
    }
    pub(super) fn stop() {}
    pub(super) fn ensure_enabled() -> Result<(), String> {
        Err("当前平台不支持鼠标手势".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(x: f64, y: f64, at: Instant) -> PointerSample {
        PointerSample {
            x,
            y,
            at,
            button_down: false,
            left_pressed: false,
            left_released: false,
            native_click_count: 0,
            cursor_is_ibeam: false,
        }
    }

    fn click(
        recognizer: &mut RapidClickRecognizer,
        x: f64,
        y: f64,
        at: Instant,
        required_clicks: u8,
    ) -> Option<(i32, i32)> {
        recognizer.push(
            PointerSample {
                x,
                y,
                at,
                button_down: true,
                left_pressed: true,
                left_released: false,
                native_click_count: 0,
                cursor_is_ibeam: false,
            },
            required_clicks,
        );
        recognizer
            .push(
                PointerSample {
                    x,
                    y,
                    at: at + Duration::from_millis(45),
                    button_down: false,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: 0,
                    cursor_is_ibeam: false,
                },
                required_clicks,
            )
            .map(|trigger| trigger.position)
    }

    #[test]
    fn deliberate_horizontal_shake_is_detected_after_dwell() {
        let start = Instant::now();
        let mut recognizer = GestureRecognizer::default();
        for (index, x) in [0.0, 90.0, 10.0, 100.0, 20.0, 110.0]
            .into_iter()
            .enumerate()
        {
            recognizer.push(sample(
                x,
                20.0,
                start + Duration::from_millis(index as u64 * 70),
            ));
        }
        assert_eq!(
            recognizer.tick(start + Duration::from_millis(500), 50),
            Some((110, 20))
        );
    }

    #[test]
    fn one_way_motion_and_button_drag_do_not_trigger() {
        let start = Instant::now();
        let mut recognizer = GestureRecognizer::default();
        for index in 0..6 {
            recognizer.push(sample(
                index as f64 * 90.0,
                0.0,
                start + Duration::from_millis(index * 60),
            ));
        }
        assert_eq!(
            recognizer.tick(start + Duration::from_millis(500), 100),
            None
        );
        recognizer.push(PointerSample {
            x: 0.0,
            y: 0.0,
            at: start + Duration::from_secs(1),
            button_down: true,
            left_pressed: false,
            left_released: false,
            native_click_count: 0,
            cursor_is_ibeam: false,
        });
        assert!(recognizer.samples.is_empty());
    }

    #[test]
    fn sensitivity_changes_thresholds() {
        assert!(thresholds(0).min_path > thresholds(100).min_path);
        assert!(thresholds(0).min_speed > thresholds(100).min_speed);
        assert!(thresholds(0).min_reversals > thresholds(100).min_reversals);
    }

    #[test]
    fn diagonal_shake_is_detected_but_slow_motion_is_not() {
        let start = Instant::now();
        let mut diagonal = GestureRecognizer::default();
        for (index, value) in [0.0, 90.0, 10.0, 100.0, 20.0, 110.0]
            .into_iter()
            .enumerate()
        {
            diagonal.push(sample(
                value,
                value,
                start + Duration::from_millis(index as u64 * 70),
            ));
        }
        assert_eq!(
            diagonal.tick(start + Duration::from_millis(500), 50),
            Some((110, 110))
        );

        let mut slow = GestureRecognizer::default();
        for (index, x) in [0.0, 90.0, 10.0, 100.0, 20.0, 110.0]
            .into_iter()
            .enumerate()
        {
            slow.push(sample(
                x,
                0.0,
                start + Duration::from_millis(index as u64 * 180),
            ));
        }
        assert_eq!(slow.tick(start + Duration::from_millis(1100), 100), None);
    }

    #[test]
    fn cooldown_prevents_a_second_immediate_trigger() {
        let start = Instant::now();
        let mut recognizer = GestureRecognizer::default();
        for (index, x) in [0.0, 90.0, 10.0, 100.0, 20.0, 110.0]
            .into_iter()
            .enumerate()
        {
            recognizer.push(sample(
                x,
                0.0,
                start + Duration::from_millis(index as u64 * 70),
            ));
        }
        assert!(recognizer
            .tick(start + Duration::from_millis(500), 50)
            .is_some());
        recognizer.push(sample(0.0, 0.0, start + Duration::from_millis(600)));
        assert!(recognizer.samples.is_empty());
    }

    #[test]
    fn session_cleanup_clears_gesture_and_click_cooldowns() {
        let start = Instant::now();
        let mut gesture = GestureRecognizer {
            cooldown_until: Some(start + COOLDOWN),
            ..Default::default()
        };
        let mut clicks = RapidClickRecognizer {
            cooldown_until: Some(start + COOLDOWN),
            ..Default::default()
        };
        gesture.reset_all();
        clicks.reset_all();
        assert!(gesture.cooldown_until.is_none());
        assert!(clicks.cooldown_until.is_none());
    }

    #[test]
    fn three_rapid_left_clicks_trigger_on_the_final_release() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        assert_eq!(click(&mut recognizer, 100.0, 80.0, start, 3), None);
        assert_eq!(
            click(
                &mut recognizer,
                102.0,
                81.0,
                start + Duration::from_millis(180),
                3,
            ),
            None,
        );
        assert_eq!(
            click(
                &mut recognizer,
                101.0,
                79.0,
                start + Duration::from_millis(360),
                3,
            ),
            Some((101, 79)),
        );
    }

    #[test]
    fn rapid_click_count_and_timeout_are_enforced() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        for index in 0..3 {
            assert_eq!(
                click(
                    &mut recognizer,
                    40.0,
                    40.0,
                    start + Duration::from_millis(index * 160),
                    4,
                ),
                None,
            );
        }
        assert_eq!(
            click(
                &mut recognizer,
                40.0,
                40.0,
                start + Duration::from_millis(480),
                4,
            ),
            Some((40, 40)),
        );

        let mut slow = RapidClickRecognizer::default();
        assert_eq!(click(&mut slow, 10.0, 10.0, start, 3), None);
        assert_eq!(
            click(
                &mut slow,
                10.0,
                10.0,
                start + RAPID_CLICK_INTERVAL + Duration::from_millis(1),
                3,
            ),
            None,
        );
        assert_eq!(
            click(
                &mut slow,
                10.0,
                10.0,
                start + RAPID_CLICK_INTERVAL + Duration::from_millis(150),
                3,
            ),
            None,
        );
    }

    #[test]
    fn dragging_does_not_count_as_a_rapid_click() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        recognizer.push(
            PointerSample {
                x: 0.0,
                y: 0.0,
                at: start,
                button_down: true,
                left_pressed: true,
                left_released: false,
                native_click_count: 0,
                cursor_is_ibeam: false,
            },
            3,
        );
        recognizer.push(
            PointerSample {
                x: 30.0,
                y: 0.0,
                at: start + Duration::from_millis(40),
                button_down: true,
                left_pressed: false,
                left_released: false,
                native_click_count: 0,
                cursor_is_ibeam: false,
            },
            3,
        );
        assert_eq!(
            recognizer.push(
                PointerSample {
                    x: 30.0,
                    y: 0.0,
                    at: start + Duration::from_millis(80),
                    button_down: false,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: 0,
                    cursor_is_ibeam: false,
                },
                3,
            ),
            None,
        );
        assert!(recognizer.clicks.is_empty());
    }

    #[test]
    fn macos_release_edge_counts_even_if_combined_button_state_is_still_down() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        for index in 0..3 {
            let at = start + Duration::from_millis(index * 160);
            assert_eq!(
                recognizer.push(
                    PointerSample {
                        x: 50.0,
                        y: 50.0,
                        at,
                        button_down: true,
                        left_pressed: true,
                        left_released: false,
                        native_click_count: 0,
                        cursor_is_ibeam: false,
                    },
                    3,
                ),
                None,
            );
            let result = recognizer.push(
                PointerSample {
                    x: 50.0,
                    y: 50.0,
                    at: at + Duration::from_millis(45),
                    button_down: true,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: 0,
                    cursor_is_ibeam: false,
                },
                3,
            );
            if index < 2 {
                assert_eq!(result, None);
            } else {
                assert_eq!(
                    result,
                    Some(RapidClickTrigger {
                        position: (50, 50),
                        cursor_is_ibeam: false,
                    })
                );
            }
        }
    }

    #[test]
    fn macos_native_click_count_triggers_without_rebuilding_prior_click_history() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        assert_eq!(
            recognizer.push(
                PointerSample {
                    x: 75.0,
                    y: 90.0,
                    at: start,
                    button_down: true,
                    left_pressed: true,
                    left_released: false,
                    native_click_count: 3,
                    cursor_is_ibeam: true,
                },
                3,
            ),
            None,
        );
        assert_eq!(
            recognizer.push(
                PointerSample {
                    x: 75.0,
                    y: 90.0,
                    at: start + Duration::from_millis(40),
                    button_down: false,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: 3,
                    cursor_is_ibeam: false,
                },
                3,
            ),
            Some(RapidClickTrigger {
                position: (75, 90),
                cursor_is_ibeam: true,
            }),
        );
    }

    #[test]
    fn rapid_click_defaults_off_and_enables_monitoring_independently_of_shake() {
        let mut settings = MouseGestureSettings::default();
        assert!(!settings.enabled);
        assert!(!settings.rapid_click_enabled);
        assert!(settings.rapid_click_input_only);
        assert!(!settings.monitoring_enabled());

        settings.rapid_click_enabled = true;
        assert!(settings.monitoring_enabled());

        settings.rapid_click_enabled = false;
        settings.enabled = true;
        assert!(settings.monitoring_enabled());
    }

    #[test]
    fn reset_all_ignores_stale_native_click_count_until_new_click_sequence() {
        let start = Instant::now();
        let mut recognizer = RapidClickRecognizer::default();
        recognizer.reset_all();
        // 系统在双击时间窗内继续递增 clickState（如 3、4），重置后的单次点击不得误触发。
        assert_eq!(
            recognizer.push(
                PointerSample {
                    x: 80.0,
                    y: 80.0,
                    at: start,
                    button_down: true,
                    left_pressed: true,
                    left_released: false,
                    native_click_count: 3,
                    cursor_is_ibeam: false,
                },
                3,
            ),
            None,
        );
        assert_eq!(
            recognizer.push(
                PointerSample {
                    x: 80.0,
                    y: 80.0,
                    at: start + Duration::from_millis(30),
                    button_down: false,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: 3,
                    cursor_is_ibeam: false,
                },
                3,
            ),
            None,
        );
        // 超过单次连击间隔后，新的单击序列（click_count == 1）重新建立，第 3 连击恢复正常触发。
        for (idx, count) in [1u8, 2, 3].into_iter().enumerate() {
            let at = start + Duration::from_millis(600 + idx as u64 * 120);
            assert_eq!(
                recognizer.push(
                    PointerSample {
                        x: 80.0,
                        y: 80.0,
                        at,
                        button_down: true,
                        left_pressed: true,
                        left_released: false,
                        native_click_count: count,
                        cursor_is_ibeam: false,
                    },
                    3,
                ),
                None,
            );
            let res = recognizer.push(
                PointerSample {
                    x: 80.0,
                    y: 80.0,
                    at: at + Duration::from_millis(30),
                    button_down: false,
                    left_pressed: false,
                    left_released: true,
                    native_click_count: count,
                    cursor_is_ibeam: false,
                },
                3,
            );
            if count < 3 {
                assert_eq!(res, None);
            } else {
                assert_eq!(
                    res,
                    Some(RapidClickTrigger {
                        position: (80, 80),
                        cursor_is_ibeam: false,
                    })
                );
            }
        }
    }
}
