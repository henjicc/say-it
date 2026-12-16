//! 共用的绘制组件：面板底、按钮底、文字标签、音量柱和计时文本。
use crate::anim::ease_in_out_cubic;
use crate::canvas::{Canvas, FontFamily, ParagraphAlign, TextAlign, TextEngine, TextStyle};
use crate::geom::{Color, Point, Rect, Stroke};
use crate::look::{Look, Tone};
use crate::svg::SvgSeg;

/// 桌面气泡 / 思考胶囊统一的左侧同心指示器中心偏移（与左圆角 R=19 DIP 严格同心）。
pub const BUBBLE_INDICATOR_X: f32 = 19.0;
/// 桌面气泡 / 思考胶囊统一的标题文字左边界（所有状态锁死 0px 对齐）。
pub const BUBBLE_TEXT_LEFT: f32 = 36.0;

const LIGHT_FG_RGB: [f32; 3] = [15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0];
const DARK_FG_RGB: [f32; 3] = [241.0 / 255.0, 245.0 / 255.0, 249.0 / 255.0];
const LIGHT_PANEL_RGB: [f32; 3] = [1.0, 1.0, 1.0];
const DARK_PANEL_RGB: [f32; 3] = [24.0 / 255.0, 27.0 / 255.0, 34.0 / 255.0];

/// 主前景色（随色调匹配主窗口 --color-fg）。
pub fn fg(look: &Look, alpha: f32) -> Color {
    let [r, g, b] = if look.theme.tone == Tone::Light {
        LIGHT_FG_RGB
    } else {
        DARK_FG_RGB
    };
    look.color(r, g, b, alpha)
}

/// 面板上的次级前景色：`weight` 为主前景色在面板底色上的混合占比（0..1），`alpha` 仅用于整体淡入淡出。
/// 预先与面板底色混合为实色，避免 `Profile::WindowsLegacy` 双重预乘把半透明文字压暗。
pub fn fg_on_panel(look: &Look, weight: f32, alpha: f32) -> Color {
    let weight = weight.clamp(0.0, 1.0);
    let (fg_rgb, bg_rgb) = if look.theme.tone == Tone::Light {
        (LIGHT_FG_RGB, LIGHT_PANEL_RGB)
    } else {
        (DARK_FG_RGB, DARK_PANEL_RGB)
    };
    let mix = |bg: f32, fg: f32| bg + (fg - bg) * weight;
    look.color(
        mix(bg_rgb[0], fg_rgb[0]),
        mix(bg_rgb[1], fg_rgb[1]),
        mix(bg_rgb[2], fg_rgb[2]),
        alpha,
    )
}

/// 品牌强调色（跟随当前主题强调色）。
pub fn accent(look: &Look, alpha: f32) -> Color {
    let [r, g, b] = look.theme.accent;
    look.color(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        alpha,
    )
}

/// 面板底：随主窗口色调切换清亮纯白浮卡或通透深灰面板，内侧一道细线稳住边缘轮廓。
/// emphasis 取 0..1，越大描边越清晰（悬停反馈）。
pub fn panel<C: Canvas>(
    canvas: &mut C,
    look: &Look,
    rect: Rect,
    radius: f32,
    alpha: f32,
    emphasis: f32,
) {
    let (fill, border) = if look.theme.tone == Tone::Light {
        (
            look.color(
                LIGHT_PANEL_RGB[0],
                LIGHT_PANEL_RGB[1],
                LIGHT_PANEL_RGB[2],
                0.97 * alpha,
            ),
            look.color(
                LIGHT_FG_RGB[0],
                LIGHT_FG_RGB[1],
                LIGHT_FG_RGB[2],
                (0.14 + 0.14 * emphasis) * alpha,
            ),
        )
    } else {
        (
            look.color(
                DARK_PANEL_RGB[0],
                DARK_PANEL_RGB[1],
                DARK_PANEL_RGB[2],
                0.96 * alpha,
            ),
            look.color(1.0, 1.0, 1.0, (0.22 + 0.16 * emphasis) * alpha),
        )
    };
    canvas.fill_rounded_rect(rect, radius, fill);
    let inner = Rect::new(
        rect.left + 0.5,
        rect.top + 0.5,
        rect.right - 0.5,
        rect.bottom - 0.5,
    );
    canvas.stroke_rounded_rect(inner, radius - 0.5, border, Stroke::plain(1.0));
}

/// 面板上的按钮底：平时不画，悬停和按下各加一层轻底色。
pub fn button_backdrop<C: Canvas>(
    canvas: &mut C,
    look: &Look,
    rect: Rect,
    radius: f32,
    hovered: bool,
    pressed: bool,
) {
    let alpha = match (pressed, hovered) {
        (true, _) => if look.theme.tone == Tone::Light { 0.12 } else { 0.22 },
        (false, true) => if look.theme.tone == Tone::Light { 0.06 } else { 0.12 },
        (false, false) => return,
    };
    let color = if look.theme.tone == Tone::Light {
        look.color(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, alpha)
    } else {
        look.color(1.0, 1.0, 1.0, alpha)
    };
    canvas.fill_rounded_rect(rect, radius, color);
}

/// 单行界面文字的样式：系统界面字体，在给定矩形内靠左、垂直居中。
pub fn label_style(size: f32, weight: u16) -> TextStyle<'static> {
    TextStyle {
        family: FontFamily::SystemUi,
        size,
        weight,
        align: TextAlign::Leading,
        paragraph: ParagraphAlign::Center,
        wrap: false,
        line_spacing: None,
    }
}

/// 按与 `label` 完全一致的规则生成单行文字排版（超出宽度时自动二分截断并追加 `…`），
/// 供模型跨帧缓存，避免动画与平滑滚动每帧重复排版。
pub fn layout_label<T: TextEngine>(
    engine: &T,
    text: &str,
    style: &TextStyle<'_>,
    width: f32,
    height: f32,
) -> Option<T::Layout> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let mut layout = engine.layout(text, style, width, height)?;
    if !style.wrap && engine.metrics(&layout).width > width + 0.5 {
        let rect = Rect::new(0.0, 0.0, width, height);
        if let Some(fitted) = fit_single_line_ellipsis(engine, text, style, rect) {
            layout = fitted;
        }
    }
    Some(layout)
}

/// 绘制由 `layout_label` 预排版好的文字布局，并做矩形裁剪兜底。
pub fn draw_label_layout<C: Canvas>(
    canvas: &mut C,
    layout: &<C::Text as TextEngine>::Layout,
    rect: Rect,
    color: Color,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    canvas.save();
    canvas.clip_rect(rect);
    canvas.draw_text(layout, Point::new(rect.left, rect.top), color, None);
    canvas.restore();
}

/// 在 rect 内画一行文字。单行不换行模式（`!style.wrap`）超出宽度时自动按字宽截断并追加 `…`，
/// 同时用 `clip_rect(rect)` 硬边界兜底，确保任何字形或高 DPI 缩放都不会溢出矩形或压盖相邻按钮。
pub fn label<C: Canvas>(
    canvas: &mut C,
    text: &str,
    style: &TextStyle<'_>,
    rect: Rect,
    color: Color,
) {
    let Some(layout) = layout_label(canvas.text(), text, style, rect.width(), rect.height()) else {
        return;
    };
    draw_label_layout(canvas, &layout, rect, color);
}

fn fit_single_line_ellipsis<T: TextEngine>(
    engine: &T,
    text: &str,
    style: &TextStyle<'_>,
    rect: Rect,
) -> Option<T::Layout> {
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(idx, _)| idx)
        .chain(std::iter::once(text.len()))
        .collect();
    if boundaries.len() <= 1 {
        return None;
    }
    // 二分查找在 rect.width() 内可容纳的最长前缀 + "…"。
    let mut lo = 0usize;
    let mut hi = boundaries.len() - 1;
    let mut best: Option<T::Layout> = None;
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate = if mid == 0 {
            "…".to_string()
        } else {
            format!("{}…", &text[..boundaries[mid]])
        };
        if let Some(layout) = engine.layout(&candidate, style, rect.width(), rect.height()) {
            if engine.metrics(&layout).width <= rect.width() + 0.5 {
                best = Some(layout);
                lo = mid;
                continue;
            }
        }
        hi = mid - 1;
    }
    best.or_else(|| engine.layout("…", style, rect.width(), rect.height()))
}

/// 单行文字 + 右侧羽化渐隐遮罩（无 `…` 省略号）：
/// 始终按完整原文排版不重截断；文字超出可见宽或右侧存在悬浮按钮（`cover_tail > 0`）时，
/// 在 `[band_top, band_bottom]` 内用同色平滑渐变羽化盖住尾部，避免悬停时文字跳动。
#[allow(clippy::too_many_arguments)]
pub fn label_feathered<C: Canvas>(
    canvas: &mut C,
    text: &str,
    style: &TextStyle<'_>,
    text_rect: Rect,
    text_color: Color,
    bg_color: Color,
    feather_w: f32,
    cover_tail: f32,
    band_top: f32,
    band_bottom: f32,
    band_right: f32,
) {
    if text_rect.width() <= 0.0 || text_rect.height() <= 0.0 {
        return;
    }
    let Some(layout) = canvas.text().layout(text, style, 2000.0, text_rect.height()) else {
        return;
    };
    let text_w = canvas.text().metrics(&layout).width;
    label_feathered_layout(
        canvas,
        &layout,
        text_w,
        text_rect,
        text_color,
        bg_color,
        feather_w,
        cover_tail,
        band_top,
        band_bottom,
        band_right,
    );
}

/// 复用已缓存单行布局绘制羽化渐隐文字，避免动画帧每帧重复触发平台文本排版。
#[allow(clippy::too_many_arguments)]
pub fn label_feathered_layout<C: Canvas>(
    canvas: &mut C,
    layout: &<C::Text as TextEngine>::Layout,
    text_w: f32,
    text_rect: Rect,
    text_color: Color,
    bg_color: Color,
    feather_w: f32,
    cover_tail: f32,
    band_top: f32,
    band_bottom: f32,
    band_right: f32,
) {
    if text_rect.width() <= 0.0 || text_rect.height() <= 0.0 {
        return;
    }
    canvas.save();
    canvas.clip_rect(text_rect);
    canvas.draw_text(layout, Point::new(text_rect.left, text_rect.top), text_color, None);
    canvas.restore();

    let overflows = text_w > text_rect.width() - 2.0;
    let tail = cover_tail.max(0.0);
    let fw = feather_w.max(1.0);
    let solid_left = (band_right - tail).clamp(text_rect.left, band_right);
    let fade_left = (solid_left - fw).max(text_rect.left);
    let text_end = text_rect.left + text_w;
    let need_mask = overflows || (tail > 0.5 && text_end > fade_left);
    if !need_mask || bg_color.a <= 0.01 {
        return;
    }

    // 16 段无重叠平滑三次渐变条：左端完全透明，右端柔和过渡至背景色，彻底告别生硬截断或省略号跳变。
    const STEPS: usize = 16;
    let span = (solid_left - fade_left).max(0.0);
    if span > 0.5 {
        let step_w = span / STEPS as f32;
        for i in 0..STEPS {
            let x0 = fade_left + i as f32 * step_w;
            let x1 = if i + 1 == STEPS {
                solid_left
            } else {
                fade_left + (i + 1) as f32 * step_w
            };
            let t = (i as f32 + 0.5) / STEPS as f32;
            let ease = if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
            };
            let col = Color::new(bg_color.r, bg_color.g, bg_color.b, bg_color.a * ease);
            canvas.fill_rounded_rect(Rect::new(x0, band_top, x1, band_bottom), 0.0, col);
        }
    }
    if band_right - solid_left > 0.5 {
        canvas.fill_rounded_rect(
            Rect::new(solid_left, band_top, band_right, band_bottom),
            0.0,
            bg_color,
        );
    }
}

/// 多层高斯衰减柔和圆角阴影：避免 1~2 层实色矩形造成的生硬台阶边。
/// `elevation` 取 0.0..=1.0 控制浮起强度（如悬停时微抬）。
pub fn soft_rounded_shadow<C: Canvas>(
    canvas: &mut C,
    rect: Rect,
    radius: f32,
    light: bool,
    alpha: f32,
    elevation: f32,
) {
    if alpha <= 0.005 {
        return;
    }
    let (r, g, b) = if light {
        (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0)
    } else {
        (0.0, 0.0, 0.0)
    };
    let elev = elevation.clamp(0.0, 1.0);
    let peak = (if light { 0.024 } else { 0.078 }) * (1.0 + elev * 0.28) * alpha;
    // 8 层由内向外平滑扩散，最外层扩散约 11.5 DIP、下移约 5.5 DIP。
    const LAYERS: [(f32, f32, f32); 8] = [
        (0.5, 0.6, 1.00),
        (1.4, 1.1, 0.86),
        (2.6, 1.7, 0.68),
        (4.0, 2.4, 0.50),
        (5.6, 3.2, 0.34),
        (7.4, 4.0, 0.22),
        (9.4, 4.8, 0.12),
        (11.5, 5.6, 0.055),
    ];
    for &(spread, dy, weight) in LAYERS.iter().rev() {
        let s = spread * (1.0 + elev * 0.14);
        let y = dy * (1.0 + elev * 0.22);
        canvas.fill_rounded_rect(
            Rect::new(rect.left - s, rect.top - s * 0.45 + y, rect.right + s, rect.bottom + s + y),
            radius + s,
            Color::new(r, g, b, peak * weight),
        );
    }
}

/// 多层高斯衰减柔和圆形阴影（与 `soft_rounded_shadow` 同一衰减曲线）。
pub fn soft_circle_shadow<C: Canvas>(
    canvas: &mut C,
    center: Point,
    radius: f32,
    light: bool,
    alpha: f32,
    elevation: f32,
) {
    if alpha <= 0.005 {
        return;
    }
    let (r, g, b) = if light {
        (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0)
    } else {
        (0.0, 0.0, 0.0)
    };
    let elev = elevation.clamp(0.0, 1.0);
    let peak = (if light { 0.024 } else { 0.078 }) * (1.0 + elev * 0.28) * alpha;
    const LAYERS: [(f32, f32, f32); 8] = [
        (0.5, 0.6, 1.00),
        (1.4, 1.1, 0.86),
        (2.6, 1.7, 0.68),
        (4.0, 2.4, 0.50),
        (5.6, 3.2, 0.34),
        (7.4, 4.0, 0.22),
        (9.4, 4.8, 0.12),
        (11.5, 5.6, 0.055),
    ];
    for &(spread, dy, weight) in LAYERS.iter().rev() {
        let s = spread * (1.0 + elev * 0.14);
        let y = dy * (1.0 + elev * 0.22);
        canvas.fill_circle(
            Point::new(center.x, center.y + y),
            radius + s,
            Color::new(r, g, b, peak * weight),
        );
    }
}

/// 将前景色按 `weight` 混合到实色背景上，避免跨渲染后端对半透明文字出现预乘差异。
pub fn mix_color(bg: Color, fg: Color, weight: f32, alpha: f32) -> Color {
    let w = weight.clamp(0.0, 1.0);
    Color::new(
        bg.r + (fg.r - bg.r) * w,
        bg.g + (fg.g - bg.g) * w,
        bg.b + (fg.b - bg.b) * w,
        alpha,
    )
}

/// 气泡/思考胶囊运行中标题的柔和呼吸文字色（2.0s 周期，0.58..0.95 亮度温和起伏，保持清晰可读）。
pub fn loading_text_color(bg: Color, fg: Color, alpha: f32, elapsed: f32) -> Color {
    let wave = 0.5 + 0.5 * (elapsed * std::f32::consts::PI).sin();
    mix_color(bg, fg, 0.58 + 0.37 * wave, alpha)
}

/// 扁平星芒核变（进行中）：在固定 16×16 同心微舞台内绘制纯扁平四芒星轻旋缩放与两粒闪烁微尘。
pub fn morph_spark_running<C: Canvas>(
    canvas: &mut C,
    center: Point,
    size: f32,
    color: Color,
    elapsed: f32,
) {
    if color.a <= 0.005 || size <= 0.5 {
        return;
    }
    let s = size / 16.0;
    // 底层极淡纯扁平圆晕，稳住 16×16 视觉锚点。
    canvas.fill_circle(
        center,
        6.4 * s,
        Color::new(color.r, color.g, color.b, 0.10 * color.a),
    );

    // 2.8s 周期：每 1.4s 缓动旋转 90° 并配合 0.92 ↔ 1.08 柔和呼吸缩放，四芒对称零接缝循环。
    let half = elapsed.rem_euclid(2.8) / 1.4;
    let (angle, scale) = if half < 1.0 {
        let e = ease_in_out_cubic(half);
        (e * std::f32::consts::FRAC_PI_2, 0.92 + 0.16 * e)
    } else {
        let e = ease_in_out_cubic(half - 1.0);
        (
            std::f32::consts::FRAC_PI_2 + e * std::f32::consts::FRAC_PI_2,
            1.08 - 0.16 * e,
        )
    };
    let (sin_a, cos_a) = angle.sin_cos();
    let k = s * scale;
    let pt = |lx: f32, ly: f32| -> (f32, f32) {
        (
            center.x + (lx * cos_a - ly * sin_a) * k,
            center.y + (lx * sin_a + ly * cos_a) * k,
        )
    };

    let p0 = pt(0.0, -5.8);
    let c01a = pt(0.5, -2.4);
    let c01b = pt(2.4, -0.5);
    let p1 = pt(5.8, 0.0);
    let c12a = pt(2.4, 0.5);
    let c12b = pt(0.5, 2.4);
    let p2 = pt(0.0, 5.8);
    let c23a = pt(-0.5, 2.4);
    let c23b = pt(-2.4, 0.5);
    let p3 = pt(-5.8, 0.0);
    let c30a = pt(-2.4, -0.5);
    let c30b = pt(-0.5, -2.4);

    let star = [
        SvgSeg::Move(p0.0, p0.1),
        SvgSeg::Bezier(c01a.0, c01a.1, c01b.0, c01b.1, p1.0, p1.1),
        SvgSeg::Bezier(c12a.0, c12a.1, c12b.0, c12b.1, p2.0, p2.1),
        SvgSeg::Bezier(c23a.0, c23a.1, c23b.0, c23b.1, p3.0, p3.1),
        SvgSeg::Bezier(c30a.0, c30a.1, c30b.0, c30b.1, p0.0, p0.1),
        SvgSeg::Close,
    ];
    canvas.fill_path(&star, color);

    // 对角两粒纯扁平轨道微尘交替明灭（1.6s 周期）。
    let twinkle = (elapsed * std::f32::consts::TAU / 1.6).sin();
    let w1 = 0.5 + 0.5 * twinkle;
    let w2 = 1.0 - w1;
    canvas.fill_circle(
        Point::new(center.x + 5.4 * s, center.y - 4.8 * s),
        (0.69 + 0.57 * w1) * s,
        Color::new(color.r, color.g, color.b, (0.15 + 0.80 * w1) * color.a),
    );
    canvas.fill_circle(
        Point::new(center.x - 5.0 * s, center.y + 5.0 * s),
        (0.57 + 0.38 * w2) * s,
        Color::new(color.r, color.g, color.b, (0.15 + 0.70 * w2) * color.a),
    );
}

/// 扁平星芒核变（完成·未读）：纯扁平翡翠绿实心圆点 + 柔和同心呼吸外环，无立体高光。
pub fn morph_spark_done_unread<C: Canvas>(
    canvas: &mut C,
    center: Point,
    green: Color,
    alpha: f32,
    elapsed: f32,
) {
    if alpha <= 0.005 {
        return;
    }
    let pulse = 0.5 + 0.5 * (elapsed * 2.6).sin();
    canvas.fill_circle(
        center,
        5.4 + pulse * 1.4,
        Color::new(green.r, green.g, green.b, (0.14 + 0.10 * (1.0 - pulse)) * alpha),
    );
    canvas.fill_circle(center, 3.8, Color::new(green.r, green.g, green.b, alpha));
}

/// 扁平星芒核变（完成·已读）：纯扁平低饱和静灰微点。
pub fn morph_spark_done_read<C: Canvas>(canvas: &mut C, center: Point, subtle: Color, alpha: f32) {
    if alpha <= 0.005 {
        return;
    }
    canvas.fill_circle(center, 2.8, Color::new(subtle.r, subtle.g, subtle.b, 0.55 * alpha));
}

/// 扁平星芒核变（出错）：与星芒同源的纯扁平珊瑚红菱形警示。
pub fn morph_spark_error<C: Canvas>(canvas: &mut C, center: Point, red: Color, alpha: f32) {
    if alpha <= 0.005 {
        return;
    }
    let diamond = |r: f32| {
        [
            SvgSeg::Move(center.x, center.y - r),
            SvgSeg::Line(center.x + r, center.y),
            SvgSeg::Line(center.x, center.y + r),
            SvgSeg::Line(center.x - r, center.y),
            SvgSeg::Close,
        ]
    };
    canvas.fill_path(
        &diamond(5.2),
        Color::new(red.r, red.g, red.b, 0.22 * alpha),
    );
    canvas.fill_path(&diamond(3.6), Color::new(red.r, red.g, red.b, alpha));
}

/// 流体三点波浪律动（智能助手等待态共用指示器）：
/// 三枚圆点按 0.16s 相位差做柔和起伏与微缩放呼吸，周期 1.35s，从容承接语音提问后的思考与检索阶段。
pub fn fluid_dots<C: Canvas>(
    canvas: &mut C,
    center: Point,
    radius: f32,
    gap: f32,
    color: Color,
    elapsed: f32,
) {
    if color.a <= 0.005 {
        return;
    }
    const PERIOD: f32 = 1.35;
    const DELAY: f32 = 0.16;
    let step = radius * 2.0 + gap;
    let lift = radius * 1.3;
    for i in 0..3 {
        let phase = ((elapsed - i as f32 * DELAY).rem_euclid(PERIOD)) / PERIOD;
        // 0..0.60 区间做一次完整的平滑起落波峰，0.60..1.0 短暂停顿保持呼吸节奏。
        let wave = if phase < 0.60 {
            let u = phase / 0.60;
            (u * std::f32::consts::PI).sin().powf(1.35)
        } else {
            0.0
        };
        let x = center.x + (i as f32 - 1.0) * step;
        let y = center.y - lift * wave;
        let r = radius * (0.86 + 0.26 * wave);
        let a = color.a * (0.36 + 0.64 * wave);
        canvas.fill_circle(Point::new(x, y), r, Color::new(color.r, color.g, color.b, a));
    }
}

/// 计时文本：不足一小时 `mm:ss`，否则 `h:mm:ss`。
pub fn format_elapsed(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// 一排居中的音量柱：柱宽、间距按设备像素取整，每根柱有自己的基础高度。
#[derive(Clone, Copy, Debug)]
pub struct LevelBars {
    /// 柱宽、间距占区域边长的比例。
    pub bar_ratio: f32,
    pub gap_ratio: f32,
    /// 每根柱满音量时的高度占区域边长的比例，长度即柱数。
    pub heights: &'static [f32],
    /// 音量再小也保留的高度比例。
    pub min_scale: f32,
}

impl LevelBars {
    /// origin 为正方形区域的左上角，area 为边长（DIP）；levels 与 heights 一一对应，取 0..1。
    pub fn draw<C: Canvas>(
        &self,
        canvas: &mut C,
        dpi: u32,
        origin: Point,
        area: f32,
        levels: &[f32],
        color: Color,
    ) {
        let dpr = dpi as f32 / 96.0;
        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
        let bar = ((area * dpr * self.bar_ratio).round() as i32).max(1) as f32 / dpr;
        let gap = ((area * dpr * self.gap_ratio).round() as i32).max(1) as f32 / dpr;
        let count = self.heights.len();
        let total = count as f32 * bar + (count - 1) as f32 * gap;
        let start = origin.x + ((area * dpr - total * dpr) / 2.0).round() / dpr;
        for (index, level) in levels.iter().enumerate() {
            let scale = level.max(self.min_scale);
            let mut height = area * self.heights[index] * scale;
            height = height.max(bar);
            let left = start + index as f32 * (bar + gap);
            let top = origin.y + (area - height) / 2.0;
            canvas.fill_rounded_rect(
                Rect::new(left, top, left + bar, top + height),
                bar / 2.0,
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Draw, RecordingCanvas};

    #[test]
    fn elapsed_switches_to_hours_after_sixty_minutes() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(59 * 60 + 59), "59:59");
        assert_eq!(format_elapsed(3600), "1:00:00");
        assert_eq!(format_elapsed(10 * 3600 + 5 * 60 + 7), "10:05:07");
    }

    #[test]
    fn level_bars_snap_to_device_pixels_and_keep_a_minimum_height() {
        const BARS: LevelBars = LevelBars {
            bar_ratio: 0.1,
            gap_ratio: 0.08,
            heights: &[0.5, 1.0, 0.5],
            min_scale: 0.2,
        };
        let mut canvas = RecordingCanvas::new(144);
        let color = Color::new(1.0, 1.0, 1.0, 1.0);
        BARS.draw(&mut canvas, 144, Point::new(10.0, 20.0), 20.0, &[0.0, 1.0, 0.5], color);
        let rects: Vec<Rect> = canvas
            .calls
            .iter()
            .map(|call| match call {
                Draw::FillRounded(rect, _, _) => *rect,
                other => panic!("unexpected draw call: {other:?}"),
            })
            .collect();
        assert_eq!(rects.len(), 3);
        // 144 dpi 下柱宽 3 设备像素、间距 2 设备像素。
        for rect in &rects {
            assert!((rect.width() * 1.5 - 3.0).abs() < 1e-4);
        }
        assert!(((rects[1].left - rects[0].right) * 1.5 - 2.0).abs() < 1e-4);
        // 静音的柱保留最小比例，满音量的柱顶满区域，全部垂直居中。
        assert!((rects[0].height() - 20.0 * 0.5 * 0.2).abs() < 1e-4);
        assert!((rects[1].height() - 20.0).abs() < 1e-4);
        for rect in &rects {
            assert!(((rect.top + rect.bottom) / 2.0 - 30.0).abs() < 1e-4);
        }
    }

    #[test]
    fn single_line_label_truncates_with_ellipsis_and_clips_to_rect() {
        let mut canvas = RecordingCanvas::new(96);
        let style = label_style(12.5, 400);
        // FakeText 按 0.6 × 12.5 = 7.5 DIP/字计，60 DIP 最多放 8 个字符（含 "…"）。
        let rect = Rect::new(32.0, 0.0, 92.0, 38.0);
        label(
            &mut canvas,
            "Rust，它相对来说最大的优势是什么",
            &style,
            rect,
            Color::new(0.0, 0.0, 0.0, 1.0),
        );
        assert!(canvas.calls.contains(&Draw::Clip(rect)));
        let drawn = canvas
            .calls
            .iter()
            .find_map(|call| match call {
                Draw::Text(text, _, _, _) => Some(text.as_str()),
                _ => None,
            })
            .expect("label should draw text");
        assert!(drawn.ends_with('…'), "expected ellipsis truncation, got: {drawn:?}");
        assert!(drawn.chars().count() <= 8, "truncated text exceeded rect width: {drawn:?}");
    }

    #[test]
    fn morph_spark_draws_flat_bezier_star_and_flat_done_dot_without_specular_highlight() {
        let mut running = RecordingCanvas::new(144);
        let blue = Color::new(0.18, 0.42, 1.0, 1.0);
        morph_spark_running(&mut running, Point::new(19.0, 19.0), 16.0, blue, 0.7);
        let fill_paths = running
            .calls
            .iter()
            .filter(|call| matches!(call, Draw::FillPath(segs, _) if segs.len() == 6))
            .count();
        let circles = running
            .calls
            .iter()
            .filter(|call| matches!(call, Draw::FillCircle(_, _, _)))
            .count();
        assert_eq!(fill_paths, 1, "运行态应绘制 1 条闭合四芒星贝塞尔填充路径");
        assert_eq!(circles, 3, "运行态应绘制 1 个底层淡圆晕 + 2 粒微尘");

        let mut done = RecordingCanvas::new(144);
        let green = Color::new(0.13, 0.77, 0.37, 1.0);
        morph_spark_done_unread(&mut done, Point::new(19.0, 19.0), green, 1.0, 0.5);
        assert_eq!(
            done.calls.len(),
            2,
            "完成未读态必须保持纯扁平（仅 1 个外环 + 1 个实心绿点，无立体高光）"
        );
        for call in &done.calls {
            match call {
                Draw::FillCircle(center, _, col) => {
                    assert_eq!(*center, Point::new(19.0, 19.0));
                    assert!((col.g - green.g).abs() < 1e-4, "不得叠加白色高光点");
                }
                other => panic!("unexpected draw call: {other:?}"),
            }
        }
    }
}
