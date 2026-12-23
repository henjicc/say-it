//! 跨平台原生会议录制条（复用 `sayit_overlay_core::recorder::Recorder`）。
//! 显示实时录制时长、麦克风与系统声音双路电平、断开警告与停止按钮，支持拖动并记忆屏幕坐标。
use crate::{
    application::Page,
    overlay_host as host,
    state::{Activity, Studio},
};
use nsh_core::prelude::*;
use sayit_overlay_core::{
    canvas::TextEngine,
    look::Look,
    recorder::{Command, Recorder, RecorderAction},
    spec::{OverlaySpec, Placement},
};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<RecorderAction>> = OnceLock::new();
static VISIBLE: AtomicBool = AtomicBool::new(false);
static STOPPED_FROM_OVERLAY: AtomicBool = AtomicBool::new(false);

pub(crate) fn take_stopped_from_overlay() -> bool {
    STOPPED_FROM_OVERLAY.swap(false, Ordering::AcqRel)
}

pub(crate) struct RecorderWindow;
impl OverlaySpec for RecorderWindow {
    const NAME: &'static str = "sayit-nsh-recorder";
    const TITLE: &'static str = "说吧！会议录制 · 测试版";
    const PLACEMENT: Placement = Placement::Screen;
    const CLICK_THROUGH: bool = false;
    type Command = Command;
    type Action = RecorderAction;
    type Model<T: TextEngine + 'static> = Recorder;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Recorder {
        Recorder::new(dpi, look)
    }
    fn dispatch(action: RecorderAction) {
        if let Some(tx) = ACTIONS.get() {
            let _ = tx.send(action);
        }
    }
}

pub(crate) fn update_levels(levels: [Option<f32>; 2]) {
    if !VISIBLE.load(Ordering::Acquire) {
        return;
    }
    let mic_lost = levels[0].is_none();
    let system_lost = levels[1].is_none();
    host::post_if_started::<RecorderWindow>(Command::SetLost {
        mic: mic_lost,
        system: system_lost,
    });
    host::post_if_started::<RecorderWindow>(Command::Levels {
        mic: levels[0].unwrap_or(0.0),
        system: levels[1].unwrap_or(0.0),
    });
}

pub(crate) fn hide() {
    if VISIBLE.swap(false, Ordering::AcqRel) {
        host::post_if_started::<RecorderWindow>(Command::Hide);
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
            match action {
                RecorderAction::Stop => {
                    if crate::developer::is_preview_recorder() {
                        crate::developer::clear_preview_recorder();
                        host::post_if_started::<RecorderWindow>(Command::Hide);
                        continue;
                    }
                    if s.busy.get_untracked() == Some((Page::Transcript, Activity::Mic)) {
                        STOPPED_FROM_OVERLAY.store(true, Ordering::Release);
                        s.stop();
                    }
                }
                RecorderAction::Moved { x, y } => {
                    if crate::developer::is_preview_recorder() {
                        continue;
                    }
                    s.prefs.update(|p| p.recorder_position = Some((x, y)));
                }
            }
        }
    });
    let recording = computed(move || s.busy.get() == Some((Page::Transcript, Activity::Mic)));
    effect(move || {
        if s.exiting.get() {
            hide();
            return;
        }
        if recording.get() {
            let position = s
                .prefs
                .with_untracked(|p| p.recorder_position)
                .filter(|&(x, y)| crate::orb::point_on_any_monitor(x, y));
            VISIBLE.store(true, Ordering::Release);
            host::post::<RecorderWindow>(Command::Show { position });
        } else {
            hide();
        }
    });
    cleanup(hide);
}
