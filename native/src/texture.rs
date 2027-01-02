use super::*;
use application::CaptionStyle;
use broadcast::{copy_row, group_header};
use std::time::Duration;

// 与正式版共用绘制和 IPC 实现；发送端名与是否覆盖活跃发送端由产品身份及隔离数据目录模式决定。
fn preserve_active_sender() -> bool {
    crate::identity::SPOUT_PRESERVE_ACTIVE_SENDER || crate::identity::is_isolated_data_dir()
}
fn spout_sender_name() -> &'static str {
    if crate::identity::is_isolated_data_dir() {
        "SayIt Live Captions (Isolated)"
    } else {
        crate::identity::SPOUT_SENDER_NAME
    }
}
use crate::native_win::{RECREATE_TARGET, d2d, rgba, system_dpi};
#[path = "../../src-tauri/src/desktop/native_win/spout.rs"]
mod spout;

pub fn shutdown() {
    spout::shutdown();
}

pub fn start(appearance: Memo<CaptionStyle>) {
    spout::ensure_started();
    cleanup(spout::shutdown);
    effect(move || {
        let p = appearance.get();
        let area = desk::displays()
            .into_iter()
            .find(|d| d.primary)
            .map(|d| d.bounds.size)
            .unwrap_or_else(|| size(px(1920.), px(1080.)));
        let frame = demo::CaptionFrame::new(&p, area.width.0, area.height.0);
        let mut style = broadcast::style(&p);
        style.font_size = (area.height.0 * p.size as f32 / 1000.).round() as u32;
        let mut data = serde_json::json!(style);
        data["width"] = frame.width.into();
        data["windowWidth"] = frame.width.into();
        data["windowHeight"] = frame.height.into();
        let anchor = ["bottom", "center", "top"][p.position.min(2)];
        let offset_y = (f64::from(area.height.0) * f64::from(p.offset) / 200.0).round();
        data["anchor"] = anchor.into();
        data["offsetY"] = offset_y.into();
        spout::set_config(data);
        spout::set_layout(frame.width.into(), frame.height.into(), anchor, offset_y);
    });
}
fn channels(text: String, translation: String, p: &CaptionStyle) -> (String, String) {
    if !p.translate {
        (text, String::new())
    } else if p.translation_only {
        (translation, String::new())
    } else {
        (text, translation)
    }
}
pub fn publish(text: String, translation: String, p: &CaptionStyle) {
    let (text, translation) = channels(text, translation, p);
    if text.is_empty() && translation.is_empty() {
        spout::clear();
        return;
    }
    spout::set_text(text, false);
    spout::set_translation(translation);
    spout::show();
}
#[test]
fn translation_only_uses_the_visible_main_channel() {
    let p = CaptionStyle {
        translate: true,
        translation_only: true,
        ..Default::default()
    };
    assert_eq!(
        channels("原文".into(), "译文".into(), &p),
        ("译文".to_owned(), String::new())
    );
}
pub fn panel(s: Studio) -> View {
    let read = move || {
        let mut v = spout::status();
        if s.preview {
            v.active = true;
            v.width = 1280;
            v.height = 160;
        }
        v
    };
    let status = signal(read());
    let refresh = move || status.set(read());
    if !s.preview {
        set_interval(Duration::from_millis(1500), refresh);
    }
    let t = theme();
    view()
        .child(group_header(
            "Spout2 共享纹理输出",
            "在 OBS 中添加 Spout2 Capture，选择此发送端并将混合模式设为预乘透明或 Alpha。",
            button("刷新状态", false, refresh),
        ))
        .child(copy_row(s, "发送端名称", move || {
            status.with(|v| v.sender_name.clone())
        }))
        .child(
            row(
                "发送端状态",
                dynamic(move || {
                    let v = status.get();
                    let (label, color) = if v.error.is_some() {
                        ("初始化失败".into(), t.err)
                    } else if !v.active {
                        ("正在初始化…".into(), t.muted)
                    } else if v.width == 0 || v.height == 0 {
                        ("已就绪".into(), t.success)
                    } else {
                        (format!("已就绪 · {} × {}", v.width, v.height), t.success)
                    };
                    line(label, 13., color)
                }),
            )
            .tooltip(
                tip("若 OBS 捕获黑屏，请在系统显示设置中将两个程序指定到同一块 GPU。")
                    .max_w(px(280.)),
            ),
        )
        .child(
            text(move || {
                status.with(|v| {
                    v.error
                        .as_deref()
                        .map(|e| crate::i18n::t(e).into_owned())
                        .unwrap_or_default()
                })
            })
                .text_size(px(12.))
                .text_color(rgb(t.err))
                .font_family(FONT),
        )
}
