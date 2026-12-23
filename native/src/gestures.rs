use super::*;
use crate::delivery::{Origin, Target};
pub use crate::application::MouseGestureOptions as Options;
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

include!("../../src-tauri/src/desktop/mouse_gesture/recognition.rs");
#[path = "../../src-tauri/src/desktop/mouse_gesture/windows.rs"]
mod platform;

enum Event {
    Sample(PointerSample),
    Configure(Options),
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
    at: Instant,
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
        if origin == Origin::Rapid
            && options.input_only
            && !target.is_some_and(|v| v.accepts_rapid_click_input(position, cursor_is_ibeam))
        {
            continue;
        }
        if tx
            .send(Trigger {
                origin,
                position,
                target,
                options,
                at,
            })
            .is_err()
        {
            break;
        }
    }
}

pub fn bind(s: Studio, attrs: WindowAttributes) {
    if s.preview {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let running = stored(false);
    effect(move || {
        let next = if s.prefs.with(|p| p.needs_setup) {
            Options::default()
        } else {
            s.prefs.with(|p| p.mouse_gesture)
        };
        if !next.active() && !running.get() {
            return;
        }
        if let Err(e) = configure(next, running.get(), tx.clone()) {
            s.message.set(format!("鼠标手势不可用：{e}"));
            if running.get() {
                platform::stop()
            }
            running.replace(false);
            s.prefs.update(|p| p.mouse_gesture = Options::default());
            return;
        }
        running.replace(next.active());
    });
    cleanup(move || {
        if running.get() {
            platform::stop()
        }
    });
    let pending = signal(0u64);
    spawn(async move {
        while let Some(trigger) = rx.recv().await {
            handle(s, trigger, &attrs, pending)
        }
    });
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

fn handle(s: Studio, event: Trigger, attrs: &WindowAttributes, pending: Signal<u64>) {
    if s.exiting.get()
        || event.options != s.prefs.with_untracked(|p| p.mouse_gesture)
        || event.at.elapsed() > Duration::from_millis(600)
        || s.recording_key.get_untracked().is_some()
        || s.modal.get_untracked().is_some()
        || s.prefs.with_untracked(|p| p.needs_setup)
    {
        return;
    }
    if let Some((page, activity)) = s.busy.get_untracked() {
        if event.options.direct
            && pending.get_untracked() == 0
            && page == Page::Dictation
            && activity == Activity::Mic
            && s.output.get_untracked().map_or_else(
                || {
                    delivery::local_window()
                        && s.page.get_untracked() == Page::Dictation
                        && s.trying.get_untracked()
                },
                |(_, origin)| origin == event.origin,
            )
        {
            s.stop()
        }
        return;
    }
    let target = event.target;
    let available = move || match target {
        Some(v) => Target::foreground().is_some_and(|now| now.same_window(v)),
        None => {
            delivery::local_window()
                && s.page.get_untracked() == Page::Dictation
                && s.trying.get_untracked()
        }
    };
    if !available() {
        return;
    }
    let start = move || {
        if let Some(target) = target {
            delivery::start_external(s, target, event.origin)
        } else {
            s.start(Page::Dictation, engine::Source::Live)
        }
    };
    if event.options.direct {
        pending.set(0);
        start();
        return;
    }
    let size_percent = s.prefs.with_untracked(|p| p.orb.size);
    let Some((side, position)) = near_cursor(event.position, size_percent) else {
        s.message.set("无法定位鼠标所在屏幕".into());
        return;
    };
    let opts = event.options;
    let generation = pending.get_untracked() + 1;
    pending.set(generation);
    let prompt = desk::window()
        .title("点击开始听写 · 测试版")
        .kind(WindowKind::Panel)
        .attributes(attrs.clone())
        .default_size(size(px(side), px(side)))
        .default_position(nsh_core::desktop::WindowPosition::At(position))
        .content(move || {
            let window = desk::current_window();
            let active = signal(false);
            let timer_window = window.clone();
            spawn(async move {
                timer(Duration::from_secs(5)).await;
                while s.orb_menu.try_get() == Some(true) {
                    timer(Duration::from_millis(250)).await;
                }
                if active.try_get() == Some(false) {
                    timer_window.close()
                }
            });
            let guard = window.clone();
            effect(move || {
                let recording = active.get();
                let busy = s.busy.get();
                if pending.get() != generation
                    || recording && busy != Some((Page::Dictation, Activity::Mic))
                    || !recording && (busy.is_some() || s.prefs.with(|p| p.mouse_gesture) != opts)
                {
                    guard.close()
                }
            });
            entrance(
                view().child(dynamic(move || {
                    let recording = active.get();
                    let window = window.clone();
                    orb_button(s, side, recording, move || {
                        if recording {
                            if s.busy.get_untracked() == Some((Page::Dictation, Activity::Mic)) {
                                s.stop()
                            }
                            return;
                        }
                        if pending.get_untracked() == generation
                            && s.prefs.with_untracked(|p| p.mouse_gesture) == opts
                            && s.busy.get_untracked().is_none()
                            && available()
                        {
                            active.set(true);
                            start()
                        } else {
                            window.close();
                        }
                    })
                })),
                0.,
            )
        });
    if desk::open_window(prompt).is_none() {
        s.message.set("无法打开听写悬浮球".into())
    }
}

// NSH 的屏幕坐标以点为单位，各显示器使用各自的原点和缩放。
fn near_cursor((x, y): (i32, i32), size_percent: i32) -> Option<(f32, Point<Points>)> {
    use windows_nsh::{
        Win32::{Foundation::POINT, Graphics::Gdi::*},
        core::PCWSTR,
    };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let id = unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info.monitorInfo).ok().ok()?;
        let stable = if EnumDisplayDevicesW(
            PCWSTR(info.szDevice.as_ptr()),
            0,
            &mut device,
            windows_nsh::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
        )
        .as_bool()
            && device.DeviceID[0] != 0
        {
            &device.DeviceID[..]
        } else {
            &info.szDevice[..]
        };
        let name = String::from_utf16_lossy(
            &stable[..stable.iter().position(|c| *c == 0).unwrap_or(stable.len())],
        );
        nsh_core::desktop::DisplayId::from_name(name.as_bytes())
    };
    let d = desk::display(id)?;
    let short = d.bounds.size.width.0.min(d.bounds.size.height.0);
    let side = crate::application::orb_extent_dip(size_percent, short);
    let b = d.visible_bounds;
    let r = info.monitorInfo.rcMonitor;
    let left = d.bounds.origin.x.0 + (x - r.left) as f32 / d.scale_factor + 12.;
    let top = d.bounds.origin.y.0 + (y - r.top) as f32 / d.scale_factor - side / 2.;
    Some((
        side,
        point(
            px(left
                .min(b.origin.x.0 + b.size.width.0 - side)
                .max(b.origin.x.0)),
            px(top
                .min(b.origin.y.0 + b.size.height.0 - side)
                .max(b.origin.y.0)),
        ),
    ))
}

pub fn controls(s: Studio, pro: bool) -> View {
    use picker::{Picker, dropdown};
    let tip = |hint: &str| line(hint, 12., theme().fg);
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
