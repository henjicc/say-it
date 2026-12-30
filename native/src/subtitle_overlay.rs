//! 跨平台原生实时字幕条（Windows Direct2D / macOS CoreGraphics，复用 `sayit_overlay_core::subtitle::Subtitle`）。
//! 支持原文/译文双轨稳定前缀增量淡入、滚动/替换定位、悬停控制条（鼠标穿透/锁定/重置/关闭）及拖拽重定位。
use crate::{
    application::{CaptionStyle, Page},
    demo,
    overlay_host as host,
    state::{Activity, Studio},
};
use nsh_core::prelude::*;
use sayit_overlay_core::{
    canvas::TextEngine,
    look::Look,
    spec::{OverlaySpec, Placement},
    subtitle::{Command, Subtitle, SubtitleAction, SubtitleConfig},
};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<SubtitleAction>> = OnceLock::new();
static VISIBLE: AtomicBool = AtomicBool::new(false);

pub(crate) struct SubtitleWindow;
impl OverlaySpec for SubtitleWindow {
    const NAME: &'static str = "sayit-nsh-subtitle";
    const TITLE: &'static str = crate::identity::TITLE_SUBTITLE;
    const PLACEMENT: Placement = Placement::Screen;
    const CLICK_THROUGH: bool = false;
    type Command = Command;
    type Action = SubtitleAction;
    type Model<T: TextEngine + 'static> = Subtitle<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Subtitle<T::Layout> {
        Subtitle::new(dpi, look)
    }
    fn dispatch(action: SubtitleAction) {
        if let Some(tx) = ACTIONS.get() {
            let _ = tx.send(action);
        }
    }
}

pub(crate) fn build_presentation(
    p: &CaptionStyle,
    screen_w: f64,
    screen_h: f64,
) -> (f32, f32, String, f32, SubtitleConfig) {
    let curves = ["ease-out", "ease-in-out", "linear", "ease-in"];
    let font_size = (screen_h * f64::from(p.size) / 1000.0).round().max(12.0);
    let width = (screen_w * f64::from(p.width) / 100.0)
        .round()
        .clamp(160.0, 2400.0);
    let lines = if p.scroll == 1 {
        p.lines.max(1) as u32
    } else {
        1
    };
    let line_height = (font_size * 1.38).round();
    let extra = if p.translate && !p.translation_only {
        line_height * f64::from(lines) + 30.0
    } else {
        0.0
    };
    let height = (line_height * f64::from(lines) + extra + 28.0).clamp(56.0, 720.0);
    let max_offset = (screen_h - height).max(0.0);
    let offset_y = (screen_h * f64::from(p.offset) / 200.0)
        .round()
        .clamp(-max_offset, max_offset);
    let anchor = match p.position {
        1 => "center",
        2 => "top",
        _ => "bottom",
    }
    .to_string();
    let config = SubtitleConfig {
        display_mode: if p.scroll == 1 { "scroll" } else { "replace" }.into(),
        font_family: if p.font.trim().is_empty() {
            if cfg!(target_os = "macos") {
                "PingFang SC".into()
            } else {
                "Microsoft YaHei".into()
            }
        } else {
            p.font.clone()
        },
        font_size,
        line_count: lines,
        text_color: format!("#{:06x}", p.ink),
        background_color: format!(
            "rgba({}, {}, {}, {:.2})",
            p.back >> 16,
            (p.back >> 8) & 255,
            p.back & 255,
            (p.opacity.clamp(0, 100) as f32) / 100.0
        ),
        rounded: f64::from(p.radius.max(0)),
        width,
        window_width: width,
        window_height: height,
        anchor: anchor.clone(),
        offset_y,
        motion_enabled: p.motion,
        motion_duration_ms: p.motion_ms.max(0) as u32,
        motion_easing: curves[p.motion_curve.min(curves.len() - 1)].into(),
        fade_enabled: p.fade,
        fade_duration_ms: p.fade_ms.max(0) as u32,
        fade_easing: curves[p.fade_curve.min(curves.len() - 1)].into(),
        translation_enabled: p.translate,
        translation_layout: if p.translation_only {
            "translationOnly"
        } else {
            "bilingual"
        }
        .into(),
        translation_order: if p.source_first {
            "sourceFirst"
        } else {
            "translationFirst"
        }
        .into(),
        click_through: p.click_through,
    };
    (width as f32, height as f32, anchor, offset_y as f32, config)
}

fn channel_texts(source: String, translation: String, style: &CaptionStyle) -> (String, String) {
    if !style.translate {
        (source, String::new())
    } else if style.translation_only {
        (translation, String::new())
    } else {
        (source, translation)
    }
}

pub(crate) fn hide() {
    if VISIBLE.swap(false, Ordering::AcqRel) {
        host::post_if_started::<SubtitleWindow>(Command::Hide);
    }
}

pub fn attach(s: Studio, desktop_caption: Memo<bool>) {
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
                SubtitleAction::Close => {
                    if crate::developer::is_preview_subtitle() {
                        crate::developer::clear_preview_subtitle();
                        host::post_if_started::<SubtitleWindow>(Command::Hide);
                        continue;
                    }
                    if s.busy.get_untracked() == Some((Page::Captions, Activity::Mic)) {
                        s.stop();
                    } else {
                        s.floating.set(false);
                        if s.interpreting.sync.get_untracked() {
                            s.interpreting.sync.set(false);
                        }
                    }
                }
                SubtitleAction::SetClickThrough(enabled) => {
                    if crate::developer::is_preview_subtitle() {
                        continue;
                    }
                    s.prefs.update(|p| p.style.click_through = enabled);
                }
            }
        }
    });
    let style_memo = computed(move || demo::caption_style(s));
    effect(move || {
        if s.exiting.get() || !desktop_caption.get() {
            hide();
            return;
        }
        let style = style_memo.get();
        let (screen_w, screen_h) = {
            #[cfg(target_os = "macos")]
            {
                if let Some((w, h)) = sayit_overlay_macos::reference_size() {
                    (w.max(640.0), h.max(360.0))
                } else {
                    let (work, _, dpi) = host::primary_monitor_metrics();
                    let scale = f64::from(dpi.max(96)) / 96.0;
                    (
                        (f64::from(work.width) / scale).max(640.0),
                        (f64::from(work.height) / scale).max(360.0),
                    )
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let (_, monitor, dpi) = host::primary_monitor_metrics();
                let scale = f64::from(dpi.max(96)) / 96.0;
                (
                    (f64::from(monitor.width) / scale).max(640.0),
                    (f64::from(monitor.height) / scale).max(360.0),
                )
            }
        };
        let (width, height, anchor, offset_y, config) =
            build_presentation(&style, screen_w, screen_h);
        host::post::<SubtitleWindow>(Command::SetLayout {
            width,
            height,
            anchor,
            offset_y,
        });
        host::post::<SubtitleWindow>(Command::SetConfig(Box::new(config)));
        if !VISIBLE.swap(true, Ordering::AcqRel) {
            host::post::<SubtitleWindow>(Command::Show);
        }
    });
    let preview_elapsed = signal(0u64);
    let preview_active = computed(move || {
        !s.exiting.get()
            && desktop_caption.get()
            && s.busy.get() != Some((Page::Captions, Activity::Mic))
            && !s.interpreting.sync.get()
    });
    let preview_gen = stored(0u64);
    effect(move || {
        let on = preview_active.get();
        let epoch = preview_gen.get().wrapping_add(1);
        preview_gen.replace(epoch);
        if !on {
            preview_elapsed.set(0);
            return;
        }
        // 本地样式预览启用 26ms 确定性时间轴（4 句循环 + 滚动累积 + 260ms 译文延迟），关闭或进入实时字幕后立即停止零空转。
        spawn(async move {
            let start = std::time::Instant::now();
            loop {
                if preview_gen.get() != epoch || s.exiting.get() || !preview_active.get_untracked() {
                    break;
                }
                preview_elapsed.set(start.elapsed().as_millis() as u64);
                timer(std::time::Duration::from_millis(26)).await;
            }
        });
    });
    effect(move || {
        if s.exiting.get() || !desktop_caption.get() {
            return;
        }
        let style = style_memo.get();
        let running =
            s.busy.get() == Some((Page::Captions, Activity::Mic)) || s.interpreting.sync.get();
        let (raw_source, raw_translation) = if running {
            (s.live_caption.get(), s.translated.get())
        } else {
            let (filter, locale) = s
                .prefs
                .with(|p| (p.subtitle_filter.clone(), crate::i18n::resolve(&p.ui_locale)));
            demo::subtitle_preview_frame_at(preview_elapsed.get(), &style, &filter, locale)
        };
        let (main, sub) = channel_texts(raw_source, raw_translation, &style);
        host::post_if_started::<SubtitleWindow>(Command::SetText {
            text: main,
            fade: false,
        });
        host::post_if_started::<SubtitleWindow>(Command::SetTranslation(sub));
    });
    cleanup(hide);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_presentation_matches_main_dimensions_and_translation_only_channel() {
        let mut style = CaptionStyle::default();
        style.translate = true;
        style.translation_only = true;
        style.click_through = true;
        style.position = 2;
        let (w, h, anchor, _, cfg) = build_presentation(&style, 1920.0, 1080.0);
        assert_eq!(anchor, "top");
        assert!(w > 0.0 && h > 0.0);
        assert!(cfg.click_through);
        assert_eq!(cfg.translation_layout, "translationOnly");
        assert_eq!(
            channel_texts("原文".into(), "Translated".into(), &style),
            ("Translated".into(), String::new())
        );

        style.translation_only = false;
        style.source_first = true;
        let (_, h_bilingual, _, _, cfg_bilingual) = build_presentation(&style, 1920.0, 1080.0);
        assert!(h_bilingual > h);
        assert_eq!(cfg_bilingual.translation_order, "sourceFirst");
        assert_eq!(
            channel_texts("原文".into(), "Translated".into(), &style),
            ("原文".into(), "Translated".into())
        );
    }
}
