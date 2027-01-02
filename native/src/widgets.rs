use crate::application::Page;
use nsh_core::{
    element::{ImageSrc, input},
    prelude::*,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub control: Control,
    pub bg: u32,
    pub stage: u32,
    pub overlay: u32,
    pub strong: u32,
    pub subtle: u32,
    pub faint: u32,
    pub surface: u32,
    pub subpanel: u32,
    pub hover: u32,
    pub row_hover: u32,
    pub fg: u32,
    pub muted: u32,
    pub line: u32,
    pub accent: u32,
    pub soft: u32,
    pub track: u32,
    pub well: u32,
    pub edge: u32,
    pub selected: u32,
    pub soft_border: u32,
    pub success: u32,
    pub warn: u32,
    pub err: u32,
    pub glass: bool,
}

const WHITE: u32 = 0xffffff;
#[derive(Clone, Copy)]
pub struct Control {
    pub bg: u32,
    pub fg: u32,
    hover: u32,
    pub pressed: u32,
}
pub fn accent() -> u32 {
    theme().control.bg
}
pub fn on_accent() -> u32 {
    theme().control.fg
}
pub(crate) fn mix(a: u32, b: u32, amount: f64) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f64;
        let y = ((b >> shift) & 255) as f64;
        ((x + (y - x) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}
fn luminance(c: u32) -> f64 {
    let channel = |shift: u32| {
        let v = ((c >> shift) & 255) as f64 / 255.;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    channel(16) * 0.2126 + channel(8) * 0.7152 + channel(0) * 0.0722
}
fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub fn readable(bg: u32, dark: bool) -> bool {
    let light = contrast(bg, 0) >= contrast(bg, WHITE);
    light != dark && contrast(bg, if dark { 0x8c8c8c } else { 0x526175 }) >= 4.5
}
fn ensure(mut color: u32, against: u32, towards: u32) -> u32 {
    if contrast(color, against) < 4.5 {
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..18 {
            let mid = (lo + hi) / 2.;
            if contrast(mix(color, towards, mid), against) >= 4.5 {
                hi = mid
            } else {
                lo = mid
            }
        }
        color = mix(color, towards, hi)
    }
    color
}
impl Control {
    pub fn new(color: u32) -> Self {
        let fg = if luminance(color) >= 0.48 { 0 } else { WHITE };
        let cont = |c| ensure(c, fg, WHITE - fg);
        let bg = cont(color);
        Self {
            bg,
            fg,
            hover: cont(mix(bg, WHITE, 0.06)),
            pressed: cont(mix(bg, 0, 0.1)),
        }
    }
}
pub fn blend(a: u32, b: u32, mix: u32) -> u32 {
    let channel =
        |n: u32| ((((a >> n) & 255) * (100 - mix) + ((b >> n) & 255) * mix + 50) / 100) << n;
    channel(0) | channel(8) | channel(16)
}
pub const REC: u32 = 0xef4444;
pub const PAD: f32 = 22.;
pub fn theme() -> Theme {
    nsh_core::element::use_context::<Theme>()
        .unwrap_or_else(|| Theme::resolve(Default::default(), dark()))
}
pub fn same_tone(c: u32, dark: bool) -> bool {
    (contrast(c, 0) < contrast(c, WHITE)) == dark
}

impl Theme {
    pub fn resolve(colors: crate::application::Colors, dark: bool) -> Self {
        Self::resolve_with_glass(colors, dark, false)
    }
    pub fn resolve_with_glass(
        colors: crate::application::Colors,
        dark: bool,
        glass: bool,
    ) -> Self {
        let a = colors.accent;
        let base = if dark { 0x111113 } else { 0xfafafb };
        let bg = if colors.soft {
            mix(a, base, 0.98)
        } else {
            colors
                .background
                .filter(|&c| same_tone(c, dark))
                .unwrap_or(base)
        };
        let surface = if dark { mix(bg, WHITE, 0.042) } else { WHITE };
        let overlay = if dark { mix(bg, WHITE, 0.058) } else { WHITE };
        let subpanel = if dark {
            mix(bg, WHITE, 0.082)
        } else {
            mix(bg, 0x0f172a, 0.032)
        };
        let toward = if dark { WHITE } else { 0 };
        let mut accent = a;
        for tint in [0., 0.18] {
            for layer in [bg, surface, overlay] {
                accent = ensure(accent, mix(layer, a, tint), toward);
            }
        }
        let edge = if dark { WHITE } else { 0x0f172a };
        let soft = blend(bg, a, 12);
        Theme {
            control: Control::new(a),
            bg,
            surface,
            subpanel,
            overlay,
            accent,
            soft,
            stage: mix(bg, if dark { 0 } else { 0x0f172a }, if dark { 0.20 } else { 0.032 }),
            strong: mix(bg, edge, if dark { 0.12 } else { 0.08 }),
            hover: mix(bg, edge, if dark { 0.072 } else { 0.042 }),
            row_hover: mix(bg, edge, if dark { 0.036 } else { 0.032 }),
            line: mix(bg, edge, if dark { 0.068 } else { 0.068 }),
            edge: mix(bg, edge, if dark { 0.12 } else { 0.115 }),
            soft_border: blend(soft, accent, if dark { 30 } else { 24 }),
            fg: if dark { 0xf2f3f5 } else { 0x111827 },
            muted: if dark { 0xb4b7be } else { 0x475569 },
            subtle: ensure(
                if dark { 0x868a94 } else { 0x5c6779 },
                if dark { subpanel } else { bg },
                toward,
            ),
            faint: if dark { 0x5a5d66 } else { 0x8c96a6 },
            track: if dark { 0x35373e } else { 0xcbd2dc },
            well: if dark { 0x1a1b1e } else { 0xebeff5 },
            selected: if dark { 0x26282e } else { WHITE },
            success: if dark { 0x34d399 } else { 0x059669 },
            warn: if dark { 0xfbbf24 } else { 0xd97706 },
            err: if dark { 0xf87171 } else { 0xdc2626 },
            glass,
        }
    }
    pub fn canvas_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba(0)
        } else {
            rgb(self.bg)
        }
    }
    pub fn surface_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.overlay << 8) | 0x3d)
        } else {
            rgb(self.surface)
        }
    }
    pub fn subpanel_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.overlay << 8) | 0x52)
        } else {
            rgb(self.subpanel)
        }
    }
    pub fn overlay_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.overlay << 8) | 0x94)
        } else {
            rgb(self.overlay)
        }
    }
    pub fn hover_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.overlay << 8) | 0x57)
        } else {
            rgb(self.hover)
        }
    }
    pub fn strong_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.overlay << 8) | 0x6b)
        } else {
            rgb(self.strong)
        }
    }
    pub fn stage_bg(self) -> nsh_core::Rgba {
        if self.glass {
            rgba((self.stage << 8) | 0x26)
        } else {
            rgb(self.stage)
        }
    }
}
#[cfg(test)]
mod palette_tests {
    use super::*;
    #[test]
    fn dark_custom_background_keeps_secondary_text_legible_in_menus() {
        let t = Theme::resolve(
            crate::application::Colors {
                background: Some(0x242424),
                ..Default::default()
            },
            true,
        );
        assert_eq!(t.bg, 0x242424);
        assert!(contrast(t.subtle, t.overlay) >= 4.5);
    }
    #[test]
    fn saved_same_tone_soft_background_is_preserved_while_opposite_tone_falls_back() {
        // 0xcbd5e1 相对浅色文字对比度低于 4.5，但属浅色调，已保存值渲染时保留（对齐 useThemeStore.ts）。
        let light = Theme::resolve(
            crate::application::Colors {
                background: Some(0xcbd5e1),
                soft: false,
                ..Default::default()
            },
            false,
        );
        assert_eq!(light.bg, 0xcbd5e1);
        let dark_opposite = Theme::resolve(
            crate::application::Colors {
                background: Some(0xf8f9fb),
                soft: false,
                ..Default::default()
            },
            true,
        );
        assert_eq!(dark_opposite.bg, 0x111113);
    }
    #[test]
    fn custom_colors_keep_controls_and_accent_text_readable() {
        for dark in [false, true] {
            let t = Theme::resolve(
                crate::application::Colors {
                    accent: if dark { 0 } else { 0xffee77 },
                    background: Some(if dark { WHITE } else { 0 }),
                    soft: false,
                },
                dark,
            );
            assert!(readable(t.bg, dark));
            for fill in [t.control.bg, t.control.hover, t.control.pressed] {
                assert!(contrast(fill, t.control.fg) >= 4.5)
            }
            assert!(contrast(t.accent, t.soft) >= 4.5)
        }
    }
    #[test]
    fn segment_padding_snaps_outer_inset_to_whole_device_pixels() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
            let inset_px = (1.0 + segment_padding(scale)) * scale;
            assert!(
                (inset_px - inset_px.round()).abs() < 1e-4,
                "scale={scale} produced non-integer inset {inset_px}px"
            );
        }
        assert_eq!(segment_padding(1.0), 2.0);
        assert_eq!(segment_padding(2.0), 2.0);
        assert!(((1.0 + segment_padding(1.5)) * 1.5 - 4.0).abs() < 1e-4);
    }
    #[test]
    fn control_shadow_is_single_lightweight_layer() {
        let light = control_shadow_for(false);
        assert_eq!(light.len(), 1);
        assert_eq!(light[0].offset_y, px(1.));
        assert_eq!(light[0].blur, px(1.));
        let dark = control_shadow_for(true);
        assert_eq!(dark.len(), 1);
        assert_eq!(dark[0].offset_y, px(1.));
        assert_eq!(dark[0].blur, px(2.));
    }
    #[test]
    fn find_enabled_segment_skips_disabled_items() {
        assert_eq!(find_enabled_segment(3, 0, 1, |i| i == 1), Some(0));
        assert_eq!(find_enabled_segment(3, 1, 1, |i| i == 1), Some(2));
        assert_eq!(find_enabled_segment(3, 1, -1, |i| i == 1), Some(0));
        assert_eq!(find_enabled_segment(2, 1, 1, |i| i == 1), Some(0));
        assert_eq!(find_enabled_segment(2, 0, 1, |_| true), None);
    }
}
use nsh_core::{Checked, LayoutAnimation, LayoutCurve, LayoutTransition, LineHeight};
pub const FONT: &str = "HarmonyOS Sans SC, MiSans, Source Han Sans SC, Noto Sans SC, system-ui, Segoe UI, Microsoft YaHei UI, Microsoft YaHei, PingFang SC, sans-serif";
pub const MONO_FONT: &str = "Cascadia Mono, JetBrains Mono, ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, Liberation Mono, Courier New, PingFang SC, Microsoft YaHei UI, monospace";
pub const FAST: f32 = 120.;
pub const COPY: &str = "M9 9h12v12H9z M5 15H3V3h12v2";
pub const NEXT: &str = "m9 6 6 6-6 6";
pub const DOWN: &str = "m6 9 6 6 6-6";
pub const CLOSE: &str = "M6 6l12 12M6 18 18 6";
pub const CHECK: &str = "M4 12l5 5L20 6";
pub const UNDO: &str = "M3 10h12a6 6 0 0 1 0 12h-4 M9 4l-6 6 6 6";
pub const SWAP: &str = "M3 8h18l-5-5M21 16H3l5 5";
pub const ORB: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M10 8a2 2 0 0 1 4 0v4a2 2 0 0 1-4 0zM7.5 11v1a4.5 4.5 0 0 0 9 0v-1M12 17v1.5";

pub fn duration(ms: f32) -> f32 {
    if reduce_motion() { 0. } else { ms }
}

pub fn reveal() {
    if !reduce_motion() {
        animate_layout(LayoutAnimation::all(LayoutTransition::new(
            LayoutCurve::EaseOut,
            180.,
        )));
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod slide;
#[cfg(any(windows, target_os = "macos"))]
pub use slide::{SlideMotion, cross_slide, outgoing};

// 无独立切换键的局部内容使用原生删除动画。
pub fn entrance(v: View, dx: f32) -> View {
    if reduce_motion() {
        return v;
    }
    animate_layout(LayoutAnimation {
        delete: Some(LayoutTransition::new(
            LayoutCurve::bezier(0.18, 1., 0.24, 1.),
            230.,
        )),
        ..Default::default()
    });
    slide(v, dx, false, 280.)
}
pub fn slide(v: View, offset: f32, vertical: bool, ms: f32) -> View {
    if reduce_motion() {
        return v;
    }
    let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
    let opacity = animated_value(0.);
    let shift = animated_value(offset);
    let _ = opacity.timing(1., ms * 0.55, ease);
    let _ = shift.timing(0., ms, ease);
    let v = v.bind_opacity(&opacity);
    if vertical {
        v.bind_translate_y(&shift)
    } else {
        v.bind_translate_x(&shift)
    }
}

pub fn raw_line(label: impl Into<String>, font: f32, color: u32) -> Text {
    text(label.into())
        .font_family(FONT)
        .text_size(px(font))
        .line_height(LineHeight::Multiple(1.45))
        .text_color(rgb(color))
}
pub fn line(label: impl Into<String>, font: f32, color: u32) -> Text {
    let raw = label.into();
    let translated = crate::i18n::t(&raw).into_owned();
    raw_line(translated, font, color)
}
/// 统一悬停提示卡片（对齐主分支 `.ui-tooltip`：不透明浮层底、1px 边框、投影、12×10 内边距与 360px 宽限）。
pub fn tooltip_box(content: impl IntoElement) -> View {
    let t = theme();
    view()
        .max_w(px(360.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.edge))
        .bg(rgb(t.overlay))
        .shadow(menu_shadow())
        .child(content)
}
pub fn tip(label: impl Into<String>) -> View {
    tooltip_box(line(label, 12., theme().fg).font_weight(FontWeight::NORMAL))
}
pub fn tip_raw(label: impl Into<String>) -> View {
    tooltip_box(raw_line(label, 12., theme().fg).font_weight(FontWeight::NORMAL))
}
pub fn heading(label: &str) -> Text {
    line(label, 18., theme().fg).font_weight(FontWeight::SEMIBOLD)
}
pub fn group(label: &str) -> View {
    view()
        .pt(px(22.))
        .pb(px(5.))
        .child(line(label, 12., theme().muted).font_weight(FontWeight::MEDIUM))
}

thread_local! {
    static LAST_FOCUS_ORIGIN: std::cell::RefCell<Option<ElementRef>> =
        const { std::cell::RefCell::new(None) };
}

pub fn record_focus_origin(el: ElementRef) {
    LAST_FOCUS_ORIGIN.with(|slot| *slot.borrow_mut() = Some(el));
}

pub fn capture_focus_origin() -> Option<ElementRef> {
    LAST_FOCUS_ORIGIN.with(|slot| *slot.borrow())
}

pub fn restore_focus_on_unmount(overlay_ref: ElementRef, prev: Option<ElementRef>) {
    cleanup(move || {
        if let Some(target) = prev {
            target.focus_back(overlay_ref);
        }
    });
}

pub fn action(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    let self_ref = element_ref();
    view()
        .element_ref(&self_ref)
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px(px(10.))
        .h(px(30.))
        .rounded(px(6.))
        .window_drag(false)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(crate::i18n::t(label).into_owned())
        .cursor_pointer()
        .transition()
        .duration(duration(FAST))
        .ease_out()
        .hover(move |v| v.bg(t.hover_bg()))
        .active(|v| v.opacity(0.76))
        .focus_visible(move |v| {
            v.outline(px(1.5))
                .outline_color(rgb(t.accent))
                .outline_offset(px(1.))
        })
        .disabled_style(|v| v.opacity(0.45))
        .on_focus(move || record_focus_origin(self_ref))
        .on_press(move || {
            record_focus_origin(self_ref);
            f();
        })
}
pub fn stop_button(label: &str, height: f32, f: impl Fn() + 'static) -> View {
    let t = theme();
    let color = if dark() { 0xf87171 } else { 0xb91c1c };
    action(label, f)
        .h(px(height))
        .rounded(px(if height > 32. { 7. } else { 6. }))
        .bg(rgb(blend(t.bg, REC, 14)))
        .border_1()
        .border_color(rgb(blend(t.bg, REC, 32)))
        .hover(move |v| v.bg(rgb(blend(t.bg, REC, 22))))
        .child(view().w(px(10.)).h(px(10.)).rounded(px(1.)).bg(rgb(color)))
        .child(
            line(label, if height > 32. { 13.5 } else { 12. }, color)
                .font_weight(FontWeight::MEDIUM),
        )
}

pub fn primary_face(v: View) -> View {
    let t = theme();
    let c = t.control;
    let shadow = |blur, color, inset| nsh_core::BoxShadow {
        offset_x: px(0.),
        offset_y: px(1.),
        blur: px(blur),
        spread: px(0.),
        color: rgba(color).into(),
        inset,
    };
    v.bg(rgb(c.bg))
        .text_color(rgb(c.fg))
        .border_1()
        .border_color(rgb(blend(c.bg, 0, 18)))
        .shadow([
            shadow(0., 0xffffff33, true),
            shadow(2., (c.bg << 8) | 0x3d, false),
        ])
        .hover(move |v| v.bg(rgb(c.hover)))
        .active(move |v| v.opacity(1.).translate_y(px(0.5)).bg(rgb(c.pressed)))
        .disabled_style(move |v| {
            v.opacity(1.)
                .bg(t.strong_bg())
                .text_color(rgb(t.faint))
                .border_color(rgba(0))
                .shadow_none()
        })
}
pub fn button(label: &str, primary: bool, f: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, f)
        .h(px(if primary { 30. } else { 26. }))
        .when(primary, primary_face)
        .child(if primary {
            text(crate::i18n::t(label).into_owned())
                .font_family(FONT)
                .text_size(px(13.))
                .line_height(LineHeight::Multiple(1.45))
                .font_weight(FontWeight::MEDIUM)
        } else {
            line(label, 12., t.muted)
        })
}

pub fn secondary_face(v: View) -> View {
    let t = theme();
    v.border_1()
        .border_color(rgb(t.edge))
        .bg(t.surface_bg())
        .shadow(control_shadow())
}

pub fn secondary(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    secondary_face(action(label, f).h(px(30.))).child(line(label, 12.5, t.fg))
}

/// 对齐 ui/src/components/ui/Button.tsx `dangerHover`：平时描边浅底，悬停浮现柔和红底红字。
pub fn danger_hover_button(label: &str, f: impl Fn() + 'static) -> View {
    let label_owned = crate::i18n::t(label).into_owned();
    danger_hover_face(action(label, f)).child(
        text(label_owned)
            .font_family(FONT)
            .text_size(px(12.5))
            .line_height(LineHeight::Multiple(1.45)),
    )
}

/// 动态文案版 `dangerHover` 按钮，避免在外部 `dynamic` 中读取忙碌状态导致整个弹层重建。
pub fn danger_hover_dynamic(
    aria_label: &str,
    label: impl Fn() -> &'static str + 'static,
    f: impl Fn() + 'static,
) -> View {
    danger_hover_face(action(aria_label, f)).child(
        text(move || crate::i18n::t(label()).into_owned())
            .font_family(FONT)
            .text_size(px(12.5))
            .line_height(LineHeight::Multiple(1.45)),
    )
}

fn danger_hover_face(v: View) -> View {
    let t = theme();
    let hover_bg = blend(t.bg, REC, 14);
    let hover_border = blend(t.bg, REC, 32);
    let active_bg = blend(t.bg, REC, 22);
    v.h(px(30.))
        .px(px(12.))
        .border_1()
        .border_color(rgb(t.edge))
        .bg(t.surface_bg())
        .text_color(rgb(t.fg))
        .hover(move |v| {
            v.bg(rgb(hover_bg))
                .border_color(rgb(hover_border))
                .text_color(rgb(t.err))
        })
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)).text_color(rgb(t.err)))
}

/// 对齐 Button `danger`：常驻柔和红底红字，用于高风险清空/删除入口。
pub fn danger_button(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    let idle_bg = blend(t.bg, REC, 14);
    let hover_bg = blend(t.bg, REC, 20);
    let active_bg = blend(t.bg, REC, 26);
    let border = blend(t.bg, REC, 22);
    let label_owned = crate::i18n::t(label).into_owned();
    action(label, f)
        .h(px(30.))
        .px(px(12.))
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(idle_bg))
        .text_color(rgb(t.err))
        .hover(move |v| v.bg(rgb(hover_bg)).border_color(rgb(border)).text_color(rgb(t.err)))
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)).text_color(rgb(t.err)))
        .child(
            text(label_owned)
                .font_family(FONT)
                .text_size(px(12.5))
                .line_height(LineHeight::Multiple(1.45)),
        )
}

pub fn danger_text_button(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    let hover_bg = blend(t.bg, REC, 14);
    let active_bg = blend(t.bg, REC, 22);
    action(label, f)
        .h(px(26.))
        .px(px(8.))
        .text_color(rgb(t.subtle))
        .hover(move |v| v.bg(rgb(hover_bg)).text_color(rgb(t.err)))
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)).text_color(rgb(t.err)))
        .child(
            text(crate::i18n::t(label).into_owned())
                .font_family(FONT)
                .text_size(px(12.)),
        )
}

pub fn danger_text_dynamic(
    aria_label: &str,
    label: impl Fn() -> &'static str + 'static,
    f: impl Fn() + 'static,
) -> View {
    let t = theme();
    let hover_bg = blend(t.bg, REC, 14);
    let active_bg = blend(t.bg, REC, 22);
    action(aria_label, f)
        .h(px(26.))
        .px(px(8.))
        .text_color(rgb(t.subtle))
        .hover(move |v| v.bg(rgb(hover_bg)).text_color(rgb(t.err)))
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)).text_color(rgb(t.err)))
        .child(
            text(move || crate::i18n::t(label()).into_owned())
                .font_family(FONT)
                .text_size(px(12.)),
        )
}

/// 对齐 Button `dangerText` 的纯图标危险操作按钮：静息中性灰，悬停变红并浮现 14% 红底。
pub fn danger_icon_button(
    label: &str,
    path: &'static str,
    size: f32,
    f: impl Fn() + 'static,
) -> View {
    let t = theme();
    let hover_bg = blend(t.bg, REC, 14);
    let active_bg = blend(t.bg, REC, 22);
    let hovered = signal(false);
    action(label, f)
        .tooltip(tip(label))
        .px(px(0.))
        .w(px(30.))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .hover(move |v| v.bg(rgb(hover_bg)))
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)))
        .child(dynamic(move || {
            glyph(path, if hovered.get() { t.err } else { t.subtle }, size)
        }))
}

/// 对齐 Button `dangerText` 的图标+文字危险操作按钮：静息中性灰，悬停图标与文字同步变红并浮现 14% 红底。
pub fn danger_icon_text_button(
    label: &str,
    path: &'static str,
    size: f32,
    f: impl Fn() + 'static,
) -> View {
    let t = theme();
    let hover_bg = blend(t.bg, REC, 14);
    let active_bg = blend(t.bg, REC, 22);
    let hovered = signal(false);
    let label_owned = crate::i18n::t(label).into_owned();
    action(label, f)
        .h(px(28.))
        .px(px(8.))
        .text_color(rgb(t.subtle))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .hover(move |v| v.bg(rgb(hover_bg)).text_color(rgb(t.err)))
        .active(move |v| v.opacity(1.).bg(rgb(active_bg)).text_color(rgb(t.err)))
        .child(dynamic(move || {
            glyph(path, if hovered.get() { t.err } else { t.subtle }, size)
        }))
        .child(
            text(label_owned)
                .font_family(FONT)
                .text_size(px(12.)),
        )
}

pub fn link_button(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, f)
        .h(px(26.))
        .px(px(6.))
        .hover(move |v| v.bg(rgb(t.soft)))
        .child(line(label, 12., t.accent))
}

/// 破坏性确认框右侧主色「取消」按钮，挂载时自动聚焦以防回车误触发危险操作。
pub fn cancel_primary_button(
    label: &str,
    auto_focus: bool,
    on_click: impl Fn() + 'static,
) -> View {
    if !auto_focus {
        return button(label, true, on_click);
    }
    let cancel_ref = element_ref();
    let did_focus = stored(false);
    button(label, true, on_click)
        .element_ref(&cancel_ref)
        .on_layout(move |_: &Bounds<Points>| {
            if !did_focus.replace(true) {
                cancel_ref.focus();
            }
        })
}

/// 统一视口居中模态确认弹层（对齐 DESIGN.md + Modal.tsx + useConfirm.tsx：
/// 头部/底栏 1px 分隔线；破坏性确认时危险按钮 `dangerHover` 放左侧，主色自动聚焦「取消」放右侧）。
pub fn confirm_modal_overlay(
    title: &str,
    description: impl Into<String>,
    confirm_label: &str,
    danger: bool,
    on_confirm: impl Fn() + 'static,
    on_cancel: impl Fn() + Copy + 'static,
) -> AnyElement {
    let t = theme();
    let desc = description.into();
    let confirm_btn = if danger {
        danger_hover_button(confirm_label, on_confirm).h(px(26.))
    } else {
        button(confirm_label, true, on_confirm).h(px(26.))
    };
    let footer = view()
        .flex_row()
        .justify_end()
        .items_center()
        .gap(px(8.))
        .px(px(24.))
        .pt(px(4.))
        .pb(px(20.))
        .child(confirm_btn)
        .child(cancel_primary_button("取消", true, on_cancel).h(px(28.)));
    let start = if reduce_motion() { 1. } else { 0. };
    let scrim = animated_value(start);
    let phase = animated_value(start);
    let scale = animated_value(0.975 + 0.025 * start);
    let offset = animated_value((1. - start) * 8.);
    if start < 1. {
        let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
        let _ = scrim.timing(1., duration(160.), ease);
        let _ = phase.timing(1., duration(180.), ease);
        let _ = scale.timing(1., duration(180.), ease);
        let _ = offset.timing(0., duration(180.), ease);
    }
    let prev_focus = capture_focus_origin();
    let overlay_ref = element_ref();
    restore_focus_on_unmount(overlay_ref, prev_focus);
    overlay()
        .element_ref(&overlay_ref)
        .on_cancel(on_cancel)
        .absolute()
        .inset(px(0.))
        .z_index(90)
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                .bind_opacity(&scrim)
                .on_press(on_cancel),
        )
        .child(
            view()
                .w_full()
                .max_w(px(430.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.overlay_bg())
                .when(t.glass, |v| v.backdrop_blur(px(12.)))
                .shadow(menu_shadow())
                .role(AccessibilityRole::AlertDialog)
                .label(crate::i18n::t(title).into_owned())
                .bind_opacity(&phase)
                .bind_scale(&scale)
                .bind_translate_y(&offset)
                .child(
                    view()
                        .px(px(24.))
                        .pt(px(20.))
                        .pb(px(8.))
                        .child(line(title, 15., t.fg).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(
                    view()
                        .px(px(24.))
                        .pb(px(16.))
                        .child(
                            line(desc, 13., t.muted)
                                .line_height(LineHeight::Multiple(1.6)),
                        ),
                )
                .child(footer),
        )
        .into_element()
}

pub fn tool(label: &str, path: &str, f: impl Fn() + 'static) -> View {
    action(label, f)
        .tooltip(tip(label))
        .px(px(0.))
        .w(px(30.))
        .child(glyph(path, theme().muted, 16.))
}

pub fn copy_button(read: impl Fn() -> String + 'static, message: Signal<String>) -> View {
    copy_action(read, message, false)
}
pub fn copy_text_button(read: impl Fn() -> String + 'static, message: Signal<String>) -> View {
    copy_action(read, message, true)
}
fn copy_action(
    read: impl Fn() -> String + 'static,
    message: Signal<String>,
    labeled: bool,
) -> View {
    let t = theme();
    let copied = signal(false);
    let face = action(if labeled { "复制文本" } else { "复制" }, move || {
        let value = read();
        if value.is_empty() {
            return;
        }
        spawn(async move {
            match set_clipboard_text(value).await {
                ClipboardWrite::Failed => {
                    message.try_set("无法复制到系统剪贴板".into());
                }
                ClipboardWrite::Written | ClipboardWrite::Requested => {
                    if !copied.try_set(true) {
                        return;
                    }
                    timer(std::time::Duration::from_millis(1300)).await;
                    copied.try_set(false);
                }
            }
        });
    });
    if labeled {
        return secondary_face(face)
            .h(px(28.))
            .child(dynamic(move || {
                line(
                    if copied.get() {
                        "已复制"
                    } else {
                        "复制文本"
                    },
                    12.,
                    t.fg,
                )
            }));
    }
    face.tooltip(tip("复制"))
        .px(px(0.))
        .w(px(if is_desktop() { 30. } else { 44. }))
        .child(dynamic(move || {
            if copied.get() {
                glyph(CHECK, t.success, 16.)
            } else {
                glyph(COPY, t.muted, 16.)
            }
        }))
}

fn row_with_label(label: &str, label_el: impl IntoElement, control: impl IntoElement) -> View {
    let t = theme();
    let row = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .min_h(px(42.))
        .py(px(4.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(6.))
        .transition_colors()
        .duration(duration(FAST))
        .hover(move |v| v.bg(rgb(t.row_hover)))
        .child(label_el)
        .child(control);
    #[cfg(any(windows, target_os = "macos"))]
    let row = crate::search::mark(row, label);
    row
}

fn hint_label(label: &str, desc: Option<String>, tooltip: impl IntoTooltip) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .min_w(px(0.))
        .rounded(px(4.))
        .focusable(true)
        .accessible(true)
        .label(crate::i18n::t(label).into_owned())
        .when_some(desc, |v, d| v.accessibility_description(d))
        .focus_visible(move |v| {
            v.outline(px(1.5))
                .outline_color(rgb(t.accent))
                .outline_offset(px(1.))
        })
        .tooltip(tooltip)
        .child(line(label, 13.5, t.fg).min_w(px(0.)))
}

pub fn row(label: &str, control: impl IntoElement) -> View {
    row_with_label(label, line(label, 13.5, theme().fg).min_w(px(0.)), control)
}

pub fn row_hint(label: &str, hint: impl Into<String>, control: impl IntoElement) -> View {
    let hint = hint.into();
    let desc = crate::i18n::t(&hint).into_owned();
    row_with_label(label, hint_label(label, Some(desc), tip(hint)), control)
}

pub fn row_tooltip(label: &str, tooltip: impl IntoTooltip, control: impl IntoElement) -> View {
    row_with_label(label, hint_label(label, None, tooltip), control)
}
pub fn value(label: &str, chevron: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, f)
        .justify_start()
        .px(px(6.))
        .mr(px(-6.))
        .gap(px(6.))
        .min_w(px(0.))
        .max_w(relative(0.68))
        .overflow_hidden()
        .tooltip(tip(label))
        .hover(move |v| v.bg(t.surface_bg()))
        .child(
            line(label, 13., t.muted)
                .flex_shrink(1.)
                .min_w(px(0.))
                .truncate(),
        )
        .child(view().flex_none().child(glyph(chevron, t.muted, 14.)))
}
pub fn checkbox(
    label: &str,
    checked: impl Fn() -> bool + 'static,
    flip: impl Fn() + 'static,
) -> View {
    let t = theme();
    let active = computed(checked);
    action(label, flip)
        .role(AccessibilityRole::Checkbox)
        .accessibility_state(move || {
            let mut state = AccessibilityState::default();
            state.checked = Some(if active.get() {
                Checked::True
            } else {
                Checked::False
            });
            state
        })
        .flex_none()
        .w(px(36.))
        .mr(px(-9.))
        .px(px(0.))
        .child(
            view()
                .w(px(18.))
                .h(px(18.))
                .rounded(px(4.))
                .border_1()
                .items_center()
                .justify_center()
                .transition_colors()
                .duration(duration(FAST))
                .border_color(move || -> AdaptiveColor {
                    rgb(if active.get() { t.control.bg } else { t.track }).into()
                })
                .bg(move || -> AdaptiveColor {
                    if active.get() {
                        rgb(t.control.bg).into()
                    } else {
                        t.surface_bg().into()
                    }
                })
                .child(
                    view()
                        .transition()
                        .duration(duration(FAST))
                        .ease_out()
                        .opacity(move || if active.get() { 1_f32 } else { 0. })
                        .scale(move || if active.get() { 1_f32 } else { 0.5 })
                        .child(glyph(CHECK, t.control.fg, 14.)),
                ),
        )
}

pub fn toggle(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    flip: impl Fn() + 'static,
) -> View {
    row(label, switch(label, checked, flip))
}
pub fn toggle_hint(
    label: &'static str,
    hint: impl Into<String>,
    checked: impl Fn() -> bool + 'static,
    flip: impl Fn() + 'static,
) -> View {
    row_hint(label, hint, switch(label, checked, flip))
}
pub fn switch(
    label: &str,
    checked: impl Fn() -> bool + 'static,
    flip: impl Fn() + 'static,
) -> View {
    let t = theme();
    let active = computed(checked);
    let dpi = pixel_ratio();
    // 先对齐物理像素，再从轨道两边各缩进同一距离，避免分数缩放下圆心漂移。
    let snap = |n: f32| (n * dpi).round() / dpi;
    let (w, h, inset) = (snap(34.), snap(19.), snap(2.));
    let dot = h - 2. * inset;
    let knob = view()
        .absolute()
        .top(px(inset))
        .left(px(inset))
        .w(px(dot))
        .h(px(dot))
        .bg(move || rgb(if active.get() { t.control.fg } else { WHITE }))
        .shadow([nsh_core::BoxShadow {
            offset_x: px(0.),
            offset_y: px(1.),
            blur: px(2.),
            spread: px(0.),
            color: rgba(0x00000033).into(),
            inset: false,
        }])
        .rounded_full()
        .transition_transform()
        .duration(duration(FAST))
        .ease_out()
        .translate_x(move || DefiniteLength::from(px(if active.get() { w - h } else { 0. })));
    let track = view()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .rounded_full()
        .transition_colors()
        .duration(duration(FAST))
        .bg(move || -> AdaptiveColor { rgb(if active.get() { accent() } else { t.track }).into() })
        .child(knob);
    action(label, move || {
        reveal();
        flip()
    })
    .role(AccessibilityRole::Switch)
    .accessibility_state(move || {
        let mut state = AccessibilityState::default();
        state.checked = Some(if active.get() {
            Checked::True
        } else {
            Checked::False
        });
        state
    })
    .px(px(0.))
    .flex_none()
    .w(px(w.max(44.)))
    .h(px(if is_desktop() { 32. } else { 44. }))
    .justify_end()
    .hover(|v| v.bg(rgba(0)))
    .child(track)
}

fn fitted_segment_width(names: &[&str]) -> f32 {
    let font = format!("500 12.5px {FONT}");
    names
        .iter()
        .map(|label| measure_text(&font, &crate::i18n::t(label)).0.ceil() + 26.)
        .sum::<f32>()
        + 4.
}

// 选项保留在同一视图树里，切换面板不重建键盘焦点。
// 紧凑分段按翻译后的按钮文字测量，避免中文等宽估算压住较长的英文标签。
pub fn fitted_segments(
    names: &[&str],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
) -> View {
    segments(names, read, set)
        .w(px(fitted_segment_width(names)))
        .max_w(relative(1.))
}

pub fn fitted_segments_with(
    names: &[&str],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
    disabled: impl Fn(usize) -> bool + 'static,
    tooltip: impl Fn(usize) -> Option<String> + 'static,
) -> View {
    segments_with(names, read, set, disabled, tooltip)
        .w(px(fitted_segment_width(names)))
        .max_w(relative(1.))
}

pub fn segments(
    names: &[&str],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
) -> View {
    segmented(names, &[], read, set)
}

pub fn segments_with(
    names: &[&str],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
    disabled: impl Fn(usize) -> bool + 'static,
    tooltip: impl Fn(usize) -> Option<String> + 'static,
) -> View {
    segment_strip(
        names,
        &[],
        None,
        Some(std::rc::Rc::new(disabled)),
        Some(std::rc::Rc::new(tooltip)),
        read,
        set,
    )
}

pub fn segmented(
    names: &[&str],
    paths: &[&'static str],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
) -> View {
    segment_strip(names, paths, None, None, None, read, set)
}

pub fn model_modes(
    hints: [&str; 3],
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
) -> View {
    segment_strip(&["停用", "按需", "常驻"], &[], Some(hints), None, None, read, set).w(px(144.))
}

fn find_enabled_segment(
    count: usize,
    start: usize,
    step: isize,
    is_disabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let len = count as isize;
    for offset in 0..count {
        let idx = ((start as isize + (offset as isize) * step).rem_euclid(len)) as usize;
        if !is_disabled(idx) {
            return Some(idx);
        }
    }
    None
}

/// 分段外框含 1pt 边框，按缩放倍率将 `1pt + padding` 贴齐整物理像素，避免 150% DPI 等倍率下上下净空隙差 1px。
fn segment_padding(scale: f32) -> f32 {
    let s = if scale.is_finite() && scale > 0. {
        scale
    } else {
        1.
    };
    let inset_px = (3. * s - 0.01).round().max(s);
    (inset_px / s - 1.).max(0.)
}

fn segment_strip(
    names: &[&str],
    paths: &[&'static str],
    mode_hints: Option<[&str; 3]>,
    disabled: Option<std::rc::Rc<dyn Fn(usize) -> bool>>,
    item_tip: Option<std::rc::Rc<dyn Fn(usize) -> Option<String>>>,
    read: impl Fn() -> usize + 'static,
    set: impl Fn(usize) + 'static,
) -> View {
    let t = theme();
    let active_color = if dark() { t.fg } else { t.accent };
    let selected = computed(read);
    let pad = computed(|| {
        let scale = nsh_core::element::desktop::window_state()
            .map(|w| w.scale_factor)
            .unwrap_or(1.);
        segment_padding(scale)
    });
    let count = names.len();
    let set = std::rc::Rc::new(set);
    let refs = std::rc::Rc::new((0..count).map(|_| element_ref()).collect::<Vec<_>>());
    let tabs = !paths.is_empty();
    let modes = mode_hints.is_some();
    let dense = !tabs && !modes && count >= 5;
    let ms = duration(if tabs || modes { 200. } else { FAST });
    view()
        .bg(rgb(t.well))
        .border_1()
        .border_color(rgb(t.line))
        .rounded(px(7.))
        .when(modes, |v| {
            v.px(px(2.))
                .py(move || DefiniteLength::from(px(pad.get())))
        })
        .when(!modes, |v| {
            v.p(move || DefiniteLength::from(px(pad.get())))
        })
        .h(px(if modes {
            28.
        } else if tabs {
            32.
        } else {
            30.
        }))
        .flex_none()
        .role(if tabs {
            AccessibilityRole::Tablist
        } else {
            AccessibilityRole::Radiogroup
        })
        .child(
            view()
                .flex_row()
                .flex_1()
                .relative()
                .gap(px(if modes { 0. } else { 2. }))
                .when(modes, |v| {
                    v.child(
                        view()
                            .absolute()
                            .top(px(0.))
                            .left(px(0.))
                            .w(px(46.))
                            .h_full()
                            .rounded(px(5.))
                            .shadow(control_shadow())
                            .pointer_events(PointerEvents::None)
                            .transition()
                            .duration(ms)
                            .ease_out()
                            .translate_x(move || {
                                DefiniteLength::from(px(46. * selected.get() as f32))
                            })
                            .bg(move || -> AdaptiveColor {
                                rgb(if selected.get() == 2 {
                                    t.control.bg
                                } else {
                                    t.selected
                                })
                                .into()
                            }),
                    )
                })
                .children(names.iter().enumerate().map(|(i, name)| {
                    let refs = refs.clone();
                    let change = set.clone();
                    let keyboard = set.clone();
                    let dis_click = disabled.clone();
                    let dis_focus = disabled.clone();
                    let dis_state = disabled.clone();
                    let dis_prop = disabled.clone();
                    let dis_key = disabled.clone();
                    let dis_pill = disabled.clone();
                    let dis_icon = disabled.clone();
                    let dis_text = disabled.clone();
                    let tip_fn = item_tip.clone();
                    action(name, move || {
                        if dis_click.as_ref().is_some_and(|f| f(i)) {
                            return;
                        }
                        change(i);
                    })
                        .when_some(mode_hints.map(|h| h[i]), |v, hint| {
                            v.tooltip(tip(hint))
                        })
                        .when_some(tip_fn, |v, tip_fn| {
                            v.tooltip(dynamic(move || match tip_fn(i) {
                                Some(msg) => tip(msg).into_element(),
                                None => view().into_element(),
                            }))
                        })
                        .element_ref(&refs[i])
                        .disabled(move || dis_prop.as_ref().is_some_and(|f| f(i)))
                        .focusable(move || {
                            !dis_focus.as_ref().is_some_and(|f| f(i)) && selected.get() == i
                        })
                        .role(if tabs {
                            AccessibilityRole::Tab
                        } else {
                            AccessibilityRole::Radio
                        })
                        .accessibility_state(move || {
                            let is_disabled = dis_state.as_ref().is_some_and(|f| f(i));
                            let is_active = !is_disabled && selected.get() == i;
                            let mut state = AccessibilityState::default();
                            state.disabled = is_disabled;
                            if tabs {
                                state.selected = is_active;
                            } else {
                                state.checked = Some(if is_active {
                                    Checked::True
                                } else {
                                    Checked::False
                                });
                            }
                            state
                        })
                        .on_key_down(move |event: &KeyEvent| {
                            let (start, step) = match event.key.as_ref() {
                                "ArrowLeft" => ((i + count - 1) % count, -1),
                                "ArrowRight" => ((i + 1) % count, 1),
                                "Home" => (0, 1),
                                "End" => (count - 1, -1),
                                _ => return,
                            };
                            let Some(to) = find_enabled_segment(count, start, step, |idx| {
                                dis_key.as_ref().is_some_and(|f| f(idx))
                            }) else {
                                return;
                            };
                            keyboard(to);
                            refs[to].focus();
                        })
                        .when(tabs, |v| v.flex_1())
                        .when(modes, |v| v.w(px(46.)).flex_none())
                        .when(!tabs && !modes, |v| v.flex_grow(1.).flex_shrink(1.))
                        .min_w(px(0.))
                        .h_full()
                        .px(px(if dense { 4. } else { 5. }))
                        .rounded(px(5.))
                        .relative()
                        .duration(ms)
                        .hover(|v| v.bg(rgba(0)))
                        .when(!modes, |v| {
                            v.child(
                                view()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(0.))
                                    .w_full()
                                    .h_full()
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .bg(rgb(t.selected))
                                    .shadow(control_shadow())
                                    .pointer_events(PointerEvents::None)
                                    .transition()
                                    .duration(ms)
                                    .opacity(move || {
                                        if !dis_pill.as_ref().is_some_and(|f| f(i))
                                            && selected.get() == i
                                        {
                                            1_f32
                                        } else {
                                            0.
                                        }
                                    }),
                            )
                        })
                        .when_some(paths.get(i).copied(), |v, path| {
                            v.child(dynamic(move || {
                                let is_disabled = dis_icon.as_ref().is_some_and(|f| f(i));
                                glyph(
                                    path,
                                    if is_disabled {
                                        t.faint
                                    } else if selected.get() == i {
                                        active_color
                                    } else {
                                        t.muted
                                    },
                                    14.,
                                )
                            }))
                        })
                        .child(
                            line(*name, if tabs || modes || dense { 12. } else { 12.5 }, t.fg)
                                .flex_shrink(1.)
                                .min_w(px(0.))
                                .truncate()
                                .font_weight(if tabs {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .transition_colors()
                                .duration(ms)
                                .text_color(move || -> AdaptiveColor {
                                    let is_disabled = dis_text.as_ref().is_some_and(|f| f(i));
                                    rgb(if modes {
                                        if selected.get() != i {
                                            t.subtle
                                        } else {
                                            [t.muted, t.fg, t.control.fg][i]
                                        }
                                    } else if is_disabled {
                                        t.faint
                                    } else if selected.get() == i {
                                        active_color
                                    } else {
                                        t.muted
                                    })
                                    .into()
                                }),
                        )
                })),
        )
}

pub fn number_input(
    label: &'static str,
    range: (u32, u32, u32),
    read: impl Fn() -> u32 + Copy + 'static,
    write: impl Fn(u32) + Copy + 'static,
) -> View {
    let (min, max, step) = range;
    let t = theme();
    let draft = signal(None::<String>);
    let apply = move |delta: i64| {
        let n = draft
            .get_untracked()
            .and_then(|text| text.trim().parse::<i64>().ok())
            .unwrap_or_else(|| i64::from(read()));
        let value = n.saturating_add(delta).clamp(min.into(), max.into()) as u32;
        if value != read() {
            write(value);
        }
        draft.set(None);
    };
    let focused = signal(false);
    effect(move || {
        if focused.get() {
            for (key, delta) in [
                ("up", i64::from(step)),
                ("down", -i64::from(step)),
                ("escape", 0),
            ] {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        for_focus: true,
                        repeat: delta != 0,
                        ..Default::default()
                    },
                    move |_| {
                        if delta == 0 {
                            draft.set(None)
                        } else {
                            apply(delta)
                        }
                    },
                );
            }
        }
    });
    view()
        .relative()
        .w(px(128.))
        .h(px(30.))
        .justify_center()
        .child(
            editor(
                label,
                "",
                30.,
                move || draft.get().unwrap_or_else(|| read().to_string()),
                move |v| draft.set(Some(v.to_string())),
            )
            .w_full()
            .pr(px(28.))
            .text_size(px(13.))
            .on_submit(move |_: &str| apply(0))
            .on_focus(move || focused.set(true))
            .on_blur(move || {
                focused.set(false);
                if draft.get_untracked().is_some() {
                    apply(0)
                }
            }),
        )
        .child(
            view().absolute().right(px(1.)).gap(px(1.)).children(
                [
                    ("增加", i64::from(step), "M6 15l6-6 6 6"),
                    ("减少", -i64::from(step), "M6 9l6 6 6-6"),
                ]
                .map(|(verb, delta, art)| {
                    action(&format!("{verb}{label}"), move || apply(delta))
                        .h(px(12.))
                        .w(px(24.))
                        .px(px(0.))
                        .rounded(px(3.))
                        .focusable(false)
                        .hover(move |v| v.bg(t.hover_bg()))
                        .child(glyph(art, t.muted, 12.))
                }),
            ),
        )
}

pub fn editor(
    label: &str,
    placeholder: impl IntoReactive<String>,
    height: f32,
    read: impl Fn() -> String + 'static,
    write: impl Fn(&str) + 'static,
) -> Input {
    let t = theme();
    let placeholder = match placeholder.into_reactive() {
        Reactive::Static(s) => Reactive::Static(crate::i18n::t(&s).into_owned()),
        Reactive::Bound(f) => {
            Reactive::Bound(std::rc::Rc::new(move || crate::i18n::t(&f()).into_owned()))
        }
    };
    input()
        .label(crate::i18n::t(label).into_owned())
        .value(read)
        .on_change(move |value: &str| write(value))
        .multiline(height > 40.)
        .placeholder(placeholder)
        .font_family(FONT)
        .text_size(px(13.))
        .line_height(LineHeight::Multiple(1.55))
        .text_color(rgb(t.fg))
        .h(px(height))
        .bg(t.surface_bg())
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(t.edge))
        .shadow(control_shadow())
        .px(px(12.))
        .py(px(if height > 40. { 10. } else { 4. }))
        .transition_colors()
        .duration(duration(FAST))
        .hover(move |v| v.border_color(rgb(t.subtle)))
        .focus(move |v| {
            v.border_color(rgb(t.accent))
                .outline(px(2.))
                .outline_color(rgb(t.soft))
        })
}

/// 字幕列表行内单层编辑框：无阴影、无悬停深色框与颜色过渡延迟，避免点击聚焦时出现黑蓝双闪。
pub fn inline_editor(
    label: &str,
    placeholder: impl IntoReactive<String>,
    height: f32,
    read: impl Fn() -> String + 'static,
    write: impl Fn(&str) + 'static,
) -> Input {
    let t = theme();
    let placeholder = match placeholder.into_reactive() {
        Reactive::Static(s) => Reactive::Static(crate::i18n::t(&s).into_owned()),
        Reactive::Bound(f) => {
            Reactive::Bound(std::rc::Rc::new(move || crate::i18n::t(&f()).into_owned()))
        }
    };
    input()
        .label(crate::i18n::t(label).into_owned())
        .value(read)
        .on_change(move |value: &str| write(value))
        .multiline(false)
        .placeholder(placeholder)
        .font_family(FONT)
        .text_size(px(14.))
        .line_height(LineHeight::Multiple(1.45))
        .text_color(rgb(t.fg))
        .h(px(height))
        .bg(rgba(0))
        .rounded(px(6.))
        .border_1()
        .border_color(rgba(0))
        .px(px(6.))
        .py(px(3.))
        .focus(move |v| v.bg(t.surface_bg()).border_color(rgb(t.accent)))
}
pub fn icon(page: Page, color: u32, size: f32) -> impl IntoElement {
    glyph(icon_path(page), color, size)
}
pub const fn icon_path(page: Page) -> &'static str {
    match page {
        Page::Dictation => "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0z M5 10v2a7 7 0 0 0 14 0v-2 M12 19v3",
        Page::Captions => {
            "M5 4h14q3 0 3 3v10q0 3-3 3H5q-3 0-3-3V7q0-3 3-3 M6 12h1m4 0h7M6 16h7m4 0h1"
        }
        Page::Transcript => {
            "M4 7V4q0-2 2-2h8l6 6v12q0 2-2 2h-.5M14 2v5q0 1 1 1h5M2 19a2 2 0 0 1 4 0v1a2 2 0 0 1-4 0v-4a6 6 0 0 1 12 0v4a2 2 0 0 1-4 0v-1a2 2 0 0 1 4 0"
        }
        Page::Assistant => "M10 4q1 8 9 9-8 1-9 9-1-8-8-9 7-1 8-9z M18 2v6m-3-3h6",
        Page::Models => "M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5M12 12v10M7 5l9 5",
        Page::Lexicon => {
            "M5 5a3 3 0 0 1 3-3h11v20H8a3 3 0 0 1-3-3zM5 19a3 3 0 0 1 3-3h11M10 2v9l3-2 3 2V2"
        }
        Page::History => "M3 4v6h6M3 10a9 9 0 1 1 1 7M12 7v6l3 2",
        Page::Developer => {
            "M12 20v-9 M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z M14.12 3.88L16 2 M21 21a4 4 0 0 0-3.81-4 M21 5a4 4 0 0 1-3.55 3.97 M22 13h-4 M3 21a4 4 0 0 1 3.81-4 M3 5a4 4 0 0 0 3.55 3.97 M6 13H2 M8 2l1.88 1.88 M9 7.13V6a3 3 0 1 1 6 0v1.13"
        }
        Page::Settings => {
            "M10 5H3 M12 19H3 M14 3v4 M16 17v4 M21 12h-9 M21 19h-5 M21 5h-7 M8 10v4 M8 12H3"
        }
    }
}
pub fn app_mark() -> View {
    let src = ImageSrc::svg_markup(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 1024 1024" fill="#ffffff"><path opacity="0.55" d="M189.8 416L189.8 416C209.7 416 224.5 434.3 220.4 453.8L192.9 583.2C189.8 597.7 177 608 162.2 608L162.2 608C142.3 608 127.5 589.7 131.6 570.2L159.1 440.8C162.2 426.3 175 416 189.8 416Z" /><path opacity="0.8" d="M337.2 384L337.2 384C367.1 384 389.4 411.5 383.2 440.7L348.7 602.8C344.1 624.5 324.9 640 302.8 640L302.8 640C272.9 640 250.6 612.5 256.8 583.3L291.3 421.2C295.9 399.5 315.1 384 337.2 384Z" /><path d="M597.2 320L667.1 320C732.1 320 764.5 320 787.1 333.4C807 345.1 821.9 363.6 829.2 385.4C837.6 410.3 830.9 442 817.4 505.5L801 582.3C791.8 625.7 787.2 647.4 775.7 663.6C765.5 677.9 751.7 689.1 735.6 696.1C717.3 704 695.2 704 650.8 704L580.9 704C515.9 704 483.5 704 460.9 690.6C441 678.9 426.1 660.4 418.8 638.6C410.4 613.7 417.1 582 430.6 518.5L447 441.7C456.2 398.3 460.8 376.6 472.3 360.4C482.5 346.1 496.3 334.9 512.4 327.9C530.7 320 552.8 320 597.2 320Z" /></svg>"##,
    );
    view()
        .w(px(16.))
        .h(px(16.))
        .rounded(px(4.))
        .bg(rgb(0x2563eb))
        .child(svg(src).w_full().h_full())
}

pub fn glyph(path: &str, color: u32, size: f32) -> impl IntoElement {
    let src = ImageSrc::svg_markup(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#{color:06x}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"##
    ));
    svg(src).w(px(size)).h(px(size))
}

pub(crate) fn layer(y: f32, blur: f32, spread: f32, color: u32) -> nsh_core::BoxShadow {
    nsh_core::BoxShadow {
        offset_x: px(0.),
        offset_y: px(y),
        blur: px(blur),
        spread: px(spread),
        color: rgba(color).into(),
        inset: false,
    }
}
fn control_shadow_for(is_dark: bool) -> Vec<nsh_core::BoxShadow> {
    if is_dark {
        vec![layer(1., 2., 0., 0x00000066)]
    } else {
        vec![layer(1., 1., 0., 0x0f172a0b)]
    }
}
pub fn control_shadow() -> Vec<nsh_core::BoxShadow> {
    control_shadow_for(dark())
}
pub fn stage_shadow() -> Vec<nsh_core::BoxShadow> {
    if dark() {
        vec![
            layer(22., 54., -10., 0x000000b8),
            layer(0., 0., 1., 0xffffff17),
        ]
    } else {
        vec![
            layer(18., 46., -12., 0x0f172a38),
            layer(0., 0., 1., 0x0f172a14),
        ]
    }
}
pub fn menu_shadow() -> Vec<nsh_core::BoxShadow> {
    if dark() {
        vec![layer(18., 44., -8., 0x000000cc)]
    } else {
        vec![
            layer(12., 32., -6., 0x0f172a29),
            layer(2., 6., 0., 0x0f172a0f),
        ]
    }
}

pub const GRID: &str = "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z";
pub const VOLUME: &str = "M3 9v6h4l5 5V4L7 9zm13-1a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14";
pub const INFO: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 11v5m0-9v.1";
pub const IMPORT: &str = "M12 15V3 M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4 M7 10l5 5 5-5";
pub const EXTERNAL_LINK: &str =
    "M15 3h6v6 M10 14L21 3 M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6";
pub const KEYBOARD: &str =
    "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M6 8h.01 M10 8h.01 M14 8h.01 M18 8h.01 M8 12h.01 M12 12h.01 M16 12h.01 M7 16h10";

#[cfg(any(windows, target_os = "macos"))]
pub fn scroll_fade(_preview: bool, content: impl IntoElement + 'static) -> View {
    scroll_fade_at(element_ref(), signal(0.), _preview, content)
}
pub fn scroll_fade_at(
    reference: ElementRef,
    offset: Signal<f32>,
    _preview: bool,
    content: impl IntoElement + 'static,
) -> View {
    let t = theme();
    let height = signal(0f32);
    let extent = signal(0f32);
    #[cfg(windows)]
    if _preview
        && std::env::args()
            .nth(11)
            .is_some_and(|s| matches!(s.as_str(), "palette" | "color"))
    {
        effect(move || {
            let end = extent.get() - height.get();
            if height.get() > 0. && end > 0. {
                reference.scroll_to(point(px(0.), px(end)), false)
            }
        });
    }
    let above = computed(move || offset.get() > 4. && extent.get() > height.get() + 4.);
    let below =
        computed(move || height.get() > 0. && offset.get() + height.get() < extent.get() - 4.);
    let hover = signal(false);
    let more = move || {
        let viewport = height.get_untracked();
        let y = (offset.get_untracked() + (viewport * 0.55).round().max(160.))
            .min(extent.get_untracked() - viewport);
        reference.scroll_to(point(px(0.), px(y.max(0.))), !reduce_motion());
    };
    view()
        .flex_1()
        .min_h(px(0.))
        .relative()
        .child(
            scroll()
                .flex_1()
                .element_ref(&reference)
                .min_h(px(0.))
                .on_layout(move |b: &Bounds<Points>| height.set(b.size.height.0))
                .on_scroll(move |e: &ScrollEvent| offset.set(e.offset.y.0))
                .mask_linear(deg(180.), move || {
                    let h = height.get();
                    let mut stops = Vec::<ColorStop>::new();
                    if above.get() {
                        let top = 24f32.min(h / 3.);
                        stops.extend(
                            [
                                (rgba(0), px(0.)),
                                (rgba(140), px(top * 0.5)),
                                (rgb(0), px(top)),
                            ]
                            .map(|(c, y)| ColorStop::from((nsh_core::Hsla::from(c), y))),
                        );
                    }
                    if below.get() {
                        let bottom = 48f32.min(h / 2.);
                        stops.extend(
                            [
                                (rgb(0), px(h - bottom)),
                                (rgba(173), px(h - bottom * 0.72)),
                                (rgba(36), px(h - bottom * 0.36)),
                                (rgba(0), px(h)),
                            ]
                            .map(|(c, y)| ColorStop::from((nsh_core::Hsla::from(c), y))),
                        );
                    }
                    stops
                })
                .child(
                    view()
                        .w_full()
                        .on_layout(move |b: &Bounds<Points>| extent.set(b.size.height.0))
                        .child(content),
                ),
        )
        .child(
            view()
                .absolute()
                .bottom(px(4.))
                .left(relative(0.5))
                .ml(px(-16.))
                .w(px(32.))
                .h(px(20.))
                .items_center()
                .justify_center()
                .pointer_events(move || {
                    if below.get() {
                        nsh_core::PointerEvents::BoxOnly
                    } else {
                        nsh_core::PointerEvents::None
                    }
                })
                .label(crate::i18n::t("向下滚动").into_owned())
                .cursor_pointer()
                .on_press(more)
                .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
                .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
                .transition()
                .duration(duration(280.))
                .ease_out()
                .opacity(move || {
                    if !below.get() {
                        0f32
                    } else if hover.get() {
                        1.
                    } else {
                        0.72
                    }
                })
                .child(glyph(DOWN, t.subtle, 15.)),
        )
}
