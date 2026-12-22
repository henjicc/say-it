//! Windows 听写指示器。窗口线程只持有当前录音的停止和取消令牌。
use crate::{
    application::{Page, Preferences},
    cancellation::CancellationFlag,
    engine::{Event, Job, Stage, Stop},
    native_win::host,
};
use sayit_overlay_core::{
    canvas::TextEngine,
    indicator::{Command, Indicator, IndicatorAction, IndicatorPosition, IndicatorState},
    look::Look,
    spec::{OverlaySpec, Placement},
    window::PlacementAnchor,
};
use std::sync::{Mutex, Weak, atomic::Ordering};
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

struct Controls {
    stop: Weak<Stop>,
    cancel: Weak<CancellationFlag>,
}
static CONTROLS: Mutex<Option<Controls>> = Mutex::new(None);

pub(crate) struct Capsule;
impl OverlaySpec for Capsule {
    const NAME: &'static str = "sayit-nsh-indicator";
    const TITLE: &'static str = "说吧！语音输入 · 测试版";
    const PLACEMENT: Placement = Placement::FollowFocus;
    const CLICK_THROUGH: bool = true;
    type Command = Command;
    type Action = IndicatorAction;
    type Model<T: TextEngine + 'static> = Indicator<T::Layout>;
    fn model<T: TextEngine + 'static>(_: u32, look: &Look) -> Indicator<T::Layout> {
        Indicator::new(look).clickable()
    }
    fn dispatch(action: IndicatorAction) {
        let controls = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = controls.as_ref() else { return };
        let Some(stop) = c.stop.upgrade() else { return };
        match action {
            IndicatorAction::Stop => stop.request(),
            IndicatorAction::SkipSmartProcessing => stop.skip_smart(),
            IndicatorAction::Cancel => {
                if let Some(cancel) = c.cancel.upgrade() {
                    cancel.store(true, Ordering::Release);
                }
                stop.request();
            }
        }
    }
}

fn style(p: &Preferences) -> Command {
    Command::SetStyle {
        position: if p.indicator_cursor {
            IndicatorPosition::Cursor
        } else {
            IndicatorPosition::Bottom
        },
        show_waveform: !p.indicator_hide_waveform,
    }
}

pub fn begin(job: &Job) {
    let p = &job.settings;
    *CONTROLS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Controls {
        stop: std::sync::Arc::downgrade(&job.stop),
        cancel: std::sync::Arc::downgrade(&job.cancel),
    });
    let mut point = POINT::default();
    let anchor = (p.indicator_cursor && unsafe { GetCursorPos(&mut point) }.is_ok())
        .then(|| PlacementAnchor::new(point.x, point.y));
    host::post::<Capsule>(style(p));
    host::post::<Capsule>(Command::SetCursorAnchor(anchor));
    host::post::<Capsule>(Command::Prepare);
    host::post::<Capsule>(Command::SetState(IndicatorState::Recording));
}

pub fn finish(notice: Option<&str>) {
    if CONTROLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .is_some()
    {
        host::post_if_started::<Capsule>(match notice {
            Some(error) => Command::ShowNotice(error.to_owned()),
            None => Command::Hide,
        });
    }
}

pub fn update(page: Page, event: &Event) {
    let command = match event {
        Event::Processing(stage) => {
            Command::SetState(if page == Page::Dictation && *stage == Stage::Smart {
                IndicatorState::SmartProcessing
            } else {
                IndicatorState::Processing
            })
        }
        Event::Level(level, _) => Command::SetWaveform {
            level: *level,
            peaks: vec![*level],
        },
        _ => return,
    };
    host::post_if_started::<Capsule>(command);
}

pub fn text(confirmed: &str, partial: &str) {
    let mut text = confirmed.to_owned();
    if !confirmed.is_empty() && !partial.is_empty() {
        text.push(' ');
    }
    let preview_from = (!partial.is_empty()).then(|| text.chars().count());
    text.push_str(partial);
    host::post_if_started::<Capsule>(Command::SetText {
        text,
        preview_from,
        fade: false,
    });
}
