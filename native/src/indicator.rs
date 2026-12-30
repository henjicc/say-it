//! 跨平台原生听写指示器。窗口线程只持有当前录音的停止和取消令牌。
use crate::{
    application::{Page, Preferences},
    cancellation::CancellationFlag,
    engine::{Event, Job, Stage, Stop},
    overlay_host as host,
};
use sayit_overlay_core::{
    canvas::TextEngine,
    indicator::{Command, Indicator, IndicatorAction, IndicatorPosition, IndicatorState},
    look::Look,
    spec::{OverlaySpec, Placement},
    window::PlacementAnchor,
};
use std::sync::{
    Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

const CLIPBOARD_FALLBACK_NOTICE_MS: u64 = 3200;
static SESSION_EPOCH: AtomicU64 = AtomicU64::new(0);
static INITIAL_STYLE: Mutex<(IndicatorPosition, bool)> =
    Mutex::new((IndicatorPosition::Bottom, true));
static WAVE_PEAKS: Mutex<[f32; 6]> = Mutex::new([0.0; 6]);

struct Controls {
    stop: Weak<Stop>,
    cancel: Weak<CancellationFlag>,
    /// 注入前已提前收起胶囊：屏蔽异步队列里滞后到达的 Processing / Level / Text 更新，
    /// 防止已收起的胶囊在文字上屏后被旧事件短暂重新唤出；但保留会话记录以支持失败兜底提示。
    hidden_for_inject: bool,
}
static CONTROLS: Mutex<Option<Controls>> = Mutex::new(None);

fn can_forward_live_update(controls: &Option<Controls>) -> bool {
    controls.as_ref().is_some_and(|c| !c.hidden_for_inject)
}

fn mark_hidden_for_inject(controls: &mut Option<Controls>) -> bool {
    let Some(c) = controls.as_mut() else {
        return false;
    };
    if c.hidden_for_inject {
        return false;
    }
    c.hidden_for_inject = true;
    true
}

pub(crate) struct Capsule;
impl OverlaySpec for Capsule {
    const NAME: &'static str = "sayit-nsh-indicator";
    const TITLE: &'static str = crate::identity::TITLE_INDICATOR;
    const PLACEMENT: Placement = Placement::FollowFocus;
    const CLICK_THROUGH: bool = true;
    type Command = Command;
    type Action = IndicatorAction;
    type Model<T: TextEngine + 'static> = Indicator<T::Layout>;
    fn model<T: TextEngine + 'static>(_: u32, look: &Look) -> Indicator<T::Layout> {
        let mut model = Indicator::new(look).clickable();
        let (position, show_waveform) = *INITIAL_STYLE.lock().unwrap_or_else(|e| e.into_inner());
        model.set_initial_style(position, show_waveform);
        model
    }
    fn dispatch(action: IndicatorAction) {
        if crate::developer::is_preview_indicator() {
            return;
        }
        let mut controls = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = controls.as_mut() else { return };
        let Some(stop) = c.stop.upgrade() else { return };
        match action {
            IndicatorAction::Stop => stop.request(),
            IndicatorAction::SkipSmartProcessing => stop.skip_smart(),
            IndicatorAction::Cancel => {
                // 屏蔽滞后的电平/状态更新，并向命令队列尾追加一次幂等 Hide，覆盖此前已入队尚未消费的 SetState。
                c.hidden_for_inject = true;
                host::post_if_started::<Capsule>(Command::Hide);
                if let Some(cancel) = c.cancel.upgrade() {
                    cancel.store(true, Ordering::Release);
                }
                stop.request();
            }
        }
    }
}

fn style(p: &Preferences) -> Command {
    let position = if p.indicator_cursor {
        IndicatorPosition::Cursor
    } else {
        IndicatorPosition::Bottom
    };
    let show_waveform = !p.indicator_hide_waveform;
    *INITIAL_STYLE.lock().unwrap_or_else(|e| e.into_inner()) = (position, show_waveform);
    Command::SetStyle {
        position,
        show_waveform,
    }
}

pub fn truncate_notice(error: &str) -> String {
    let translated;
    let normalized = if error.trim() == "没有识别到语音" {
        crate::i18n::tr3("未识别到内容", "未辨識到內容", "No speech detected")
    } else {
        translated = crate::i18n::t(error);
        translated.as_ref()
    };
    let first_line = normalized.lines().next().unwrap_or("").trim();
    const MAX: usize = 72;
    if first_line.chars().count() > MAX {
        let mut s: String = first_line.chars().take(MAX).collect();
        s.push('…');
        s
    } else {
        first_line.to_owned()
    }
}

fn prepare_anchor(p: &Preferences) -> Option<PlacementAnchor> {
    if !p.indicator_cursor {
        return None;
    }
    host::cursor_anchor()
}

pub(crate) fn preview_style(p: &Preferences) {
    let anchor = prepare_anchor(p);
    host::post::<Capsule>(style(p));
    host::post::<Capsule>(Command::SetCursorAnchor(anchor));
}

pub fn begin(job: &Job) {
    let p = &job.settings;
    let anchor = prepare_anchor(p);
    let style_cmd = style(p);
    *WAVE_PEAKS.lock().unwrap_or_else(|e| e.into_inner()) = [0.0; 6];
    let mut guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    SESSION_EPOCH.fetch_add(1, Ordering::AcqRel);
    *guard = Some(Controls {
        stop: std::sync::Arc::downgrade(&job.stop),
        cancel: std::sync::Arc::downgrade(&job.cancel),
        hidden_for_inject: false,
    });
    host::post::<Capsule>(style_cmd);
    host::post::<Capsule>(Command::SetCursorAnchor(anchor));
    host::post::<Capsule>(Command::Prepare);
    host::post::<Capsule>(Command::SetState(IndicatorState::Recording));
}

pub fn current_epoch() -> u64 {
    SESSION_EPOCH.load(Ordering::Acquire)
}

pub fn show_notice_if_epoch(p: &Preferences, expected_epoch: u64, message: &str) {
    if SESSION_EPOCH.load(Ordering::Acquire) != expected_epoch {
        return;
    }
    show_notice(p, message);
}

pub fn show_notice(p: &Preferences, message: &str) {
    SESSION_EPOCH.fetch_add(1, Ordering::AcqRel);
    let anchor = prepare_anchor(p);
    host::post::<Capsule>(style(p));
    host::post::<Capsule>(Command::SetCursorAnchor(anchor));
    host::post::<Capsule>(Command::Prepare);
    host::post::<Capsule>(Command::ShowNotice(truncate_notice(message)));
}

pub fn hide_before_inject() {
    let mut guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    if mark_hidden_for_inject(&mut guard) {
        host::post_if_started::<Capsule>(Command::Hide);
    }
}

pub fn finish(notice: Option<&str>) {
    let mut guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(controls) = guard.take() {
        SESSION_EPOCH.fetch_add(1, Ordering::AcqRel);
        match notice {
            Some(error) => {
                host::post_if_started::<Capsule>(Command::Prepare);
                host::post_if_started::<Capsule>(Command::ShowNotice(truncate_notice(error)));
            }
            None if !controls.hidden_for_inject => {
                host::post_if_started::<Capsule>(Command::Hide);
            }
            None => {}
        }
    }
}

pub fn finish_fallback() {
    let mut guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    if guard.take().is_some() {
        let epoch = SESSION_EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
        host::post_if_started::<Capsule>(Command::Prepare);
        host::post_if_started::<Capsule>(Command::SetState(IndicatorState::Fallback));
        drop(guard);
        let _ = std::thread::Builder::new()
            .name("sayit-indicator-fallback".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(CLIPBOARD_FALLBACK_NOTICE_MS));
                if SESSION_EPOCH.load(Ordering::Acquire) == epoch {
                    host::post_if_started::<Capsule>(Command::Hide);
                }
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
        Event::Level(level, _) => {
            let peaks = {
                let mut guard = WAVE_PEAKS.lock().unwrap_or_else(|e| e.into_inner());
                guard.rotate_left(1);
                guard[5] = (*level).clamp(0.0, 1.0);
                guard.to_vec()
            };
            Command::SetWaveform {
                level: *level,
                peaks,
            }
        }
        _ => return,
    };
    let guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    if can_forward_live_update(&guard) {
        host::post_if_started::<Capsule>(command);
    }
}

pub fn text(confirmed: &str, partial: &str) {
    let guard = CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    if !can_forward_live_update(&guard) {
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_before_inject_suppresses_stale_updates_without_dropping_session() {
        let stop = std::sync::Arc::new(Stop::default());
        let cancel = std::sync::Arc::new(CancellationFlag::default());
        let mut controls = Some(Controls {
            stop: std::sync::Arc::downgrade(&stop),
            cancel: std::sync::Arc::downgrade(&cancel),
            hidden_for_inject: false,
        });
        assert!(can_forward_live_update(&controls));
        // 注入前提前收起：首次触发 Hide，重复调用幂等不重发，后续滞后 Processing/Level/Text 一律拦截。
        assert!(mark_hidden_for_inject(&mut controls));
        assert!(!mark_hidden_for_inject(&mut controls));
        assert!(!can_forward_live_update(&controls));
        // 会话仍在，注入失败兜底或 finish 仍能接管。
        assert!(controls.take().is_some_and(|c| c.hidden_for_inject));
        assert!(!can_forward_live_update(&controls));
    }
}
