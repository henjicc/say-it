//! Canvas / TextEngine 的 Direct2D 渲染实现；图形工厂、字体格式与软件渲染目标在同一 UI 线程上共享。
use super::{
    create_d2d_factory, create_dc_render_target, create_dwrite_factory, create_text_format_weight,
    path_geometry, svg_path_geometry, svg_path_geometry_stroke, Dib, RECREATE_TARGET,
};
use sayit_overlay_core::canvas::*;
use sayit_overlay_core::geom::{Color, LineCap, LineJoin, Point, Rect, Stroke, Transform};
use sayit_overlay_core::svg::SvgSeg;
use sayit_overlay_core::window::CursorShape;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use windows::core::{IUnknown, HSTRING};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::{
    LoadCursorW, HCURSOR, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
};

const MONOSPACE: &str = "Consolas";

fn text_range(start: u32, len: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE {
        startPosition: start,
        length: len,
    }
}

#[derive(PartialEq, Eq)]
struct FormatKey {
    family: Cow<'static, str>,
    size: u32,
    weight: u16,
    align: TextAlign,
    paragraph: ParagraphAlign,
}

pub(crate) struct DWriteText {
    factory: IDWriteFactory,
    formats: RefCell<Vec<(FormatKey, IDWriteTextFormat)>>,
    wide_scratch: RefCell<Vec<u16>>,
    monospace: HSTRING,
}
impl DWriteText {
    pub(crate) fn new() -> Result<Self, String> {
        Ok(Self {
            factory: create_dwrite_factory()?,
            formats: RefCell::new(Vec::new()),
            wide_scratch: RefCell::new(Vec::new()),
            monospace: HSTRING::from(MONOSPACE),
        })
    }
    pub(crate) fn trim_scratch(&self) {
        let mut wide = self.wide_scratch.borrow_mut();
        if wide.capacity() > 1024 {
            *wide = Vec::new();
        }
        let mut formats = self.formats.borrow_mut();
        if formats.len() > 32 {
            let excess = formats.len() - 32;
            formats.drain(..excess);
        }
    }
    fn format(&self, style: &TextStyle<'_>) -> Option<IDWriteTextFormat> {
        let family = match style.family {
            FontFamily::SystemUi => "Microsoft YaHei UI",
            FontFamily::Named(name) => name,
            FontFamily::Monospace => MONOSPACE,
        };
        let size = style.size.to_bits();
        {
            let formats = self.formats.borrow();
            if let Some((_, format)) = formats.iter().find(|(k, _)| {
                k.size == size
                    && k.weight == style.weight
                    && k.align == style.align
                    && k.paragraph == style.paragraph
                    && k.family.as_ref() == family
            }) {
                return Some(format.clone());
            }
        }
        let format = match create_text_format_weight(
            &self.factory,
            family,
            style.size,
            DWRITE_FONT_WEIGHT(style.weight as i32),
            style.align == TextAlign::Center,
            style.paragraph == ParagraphAlign::Center,
        ) {
            Ok(format) => format,
            Err(error) => {
                eprintln!("[native-overlay] {error}");
                return None;
            }
        };
        let owned_family = match style.family {
            FontFamily::SystemUi => Cow::Borrowed("Microsoft YaHei UI"),
            FontFamily::Monospace => Cow::Borrowed(MONOSPACE),
            FontFamily::Named(name) => Cow::Owned(name.to_owned()),
        };
        let mut formats = self.formats.borrow_mut();
        if formats.len() >= 64 {
            formats.remove(0);
        }
        formats.push((
            FormatKey {
                family: owned_family,
                size,
                weight: style.weight,
                align: style.align,
                paragraph: style.paragraph,
            },
            format.clone(),
        ));
        Some(format)
    }
}
impl TextEngine for DWriteText {
    type Layout = IDWriteTextLayout;
    fn layout(
        &self,
        text: &str,
        style: &TextStyle<'_>,
        max_width: f32,
        max_height: f32,
    ) -> Option<Self::Layout> {
        let format = self.format(style)?;
        let mut wide = self.wide_scratch.borrow_mut();
        wide.clear();
        wide.extend(text.encode_utf16());
        let result = unsafe {
            (|| -> windows::core::Result<_> {
                let layout = self
                    .factory
                    .CreateTextLayout(&wide, &format, max_width, max_height)?;
                if !style.wrap {
                    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                }
                if let Some(spacing) = style.line_spacing {
                    layout.SetLineSpacing(
                        DWRITE_LINE_SPACING_METHOD_UNIFORM,
                        spacing.height,
                        spacing.baseline,
                    )?;
                }
                Ok(layout)
            })()
        };
        match result {
            Ok(layout) => Some(layout),
            Err(error) => {
                eprintln!("[native-overlay] 创建文字布局失败：{error}");
                None
            }
        }
    }
    fn metrics(&self, layout: &Self::Layout) -> TextMetrics {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if let Err(error) = unsafe { layout.GetMetrics(&mut metrics) } {
            eprintln!("[native-overlay] 测量文字失败：{error}");
        }
        TextMetrics {
            left: metrics.left,
            top: metrics.top,
            width: metrics.width,
            height: metrics.height,
            line_count: metrics.lineCount,
        }
    }
    fn layout_rich(
        &self,
        text: &str,
        style: &TextStyle<'_>,
        runs: &[TextRun],
        max_width: f32,
        max_height: f32,
    ) -> Option<Self::Layout> {
        let layout = self.layout(text, style, max_width, max_height)?;
        let result = unsafe {
            (|| -> windows::core::Result<()> {
                for run in runs {
                    let range = text_range(run.utf16_start, run.utf16_len);
                    if run.bold {
                        layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range)?;
                    }
                    if run.italic {
                        layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                    }
                    if run.mono {
                        layout.SetFontFamilyName(&self.monospace, range)?;
                    }
                    if run.underline {
                        layout.SetUnderline(true, range)?;
                    }
                    if run.strikethrough {
                        layout.SetStrikethrough(true, range)?;
                    }
                }
                Ok(())
            })()
        };
        if let Err(error) = result {
            eprintln!("[native-overlay] 设置富文本样式失败：{error}");
        }
        Some(layout)
    }
    fn hit_test(&self, layout: &Self::Layout, point: Point) -> u32 {
        let mut trailing = BOOL::default();
        let mut inside = BOOL::default();
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        match unsafe {
            layout.HitTestPoint(point.x, point.y, &mut trailing, &mut inside, &mut metrics)
        } {
            Ok(()) if trailing.as_bool() => metrics.textPosition + metrics.length,
            Ok(()) => metrics.textPosition,
            Err(error) => {
                eprintln!("[native-overlay] 文字命中测试失败：{error}");
                0
            }
        }
    }
    fn caret_rect(&self, layout: &Self::Layout, index: u32) -> Rect {
        let (mut x, mut y) = (0.0, 0.0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        match unsafe { layout.HitTestTextPosition(index, false, &mut x, &mut y, &mut metrics) } {
            Ok(()) => Rect::new(x, metrics.top, x, metrics.top + metrics.height),
            Err(error) => {
                eprintln!("[native-overlay] 读取光标位置失败：{error}");
                Rect::ZERO
            }
        }
    }
    fn range_rects(&self, layout: &Self::Layout, start: u32, len: u32) -> Vec<Rect> {
        if len == 0 {
            return Vec::new();
        }
        let mut count = 0;
        // 第一次只取所需条数：缓冲不够时返回 E_NOT_SUFFICIENT_BUFFER，属预期。
        let _ = unsafe { layout.HitTestTextRange(start, len, 0.0, 0.0, None, &mut count) };
        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        if let Err(error) = unsafe {
            layout.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut metrics), &mut count)
        } {
            eprintln!("[native-overlay] 读取选中范围失败：{error}");
            return Vec::new();
        }
        metrics.truncate(count as usize);
        metrics
            .iter()
            .map(|m| Rect::new(m.left, m.top, m.left + m.width, m.top + m.height))
            .collect()
    }
}

/// 设备无关几何跨帧缓存；画刷和渲染目标由线程共享软件资源或 GPU 表面持有。
#[derive(Default)]
pub(crate) struct D2dResources {
    icons: HashMap<(&'static str, bool), ID2D1PathGeometry>,
    strokes: HashMap<(LineCap, LineJoin), ID2D1StrokeStyle>,
}

/// 字幕模糊入场复用的临时软件渲染目标与 DIB，空闲后整套释放。
pub(crate) struct BlurScratch {
    dib: Dib,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
}

/// 同线程全部软件分层窗口共享的唯一 WARP D2D 渲染目标与画刷池，空闲后整套释放。
pub(crate) struct SharedSoftwareTarget {
    pub(crate) target: ID2D1DCRenderTarget,
    pub(crate) brush: ID2D1SolidColorBrush,
    pub(crate) tint_brushes: Vec<ID2D1SolidColorBrush>,
}

#[derive(Default)]
pub(crate) struct SharedSoftwareResources {
    pub(crate) target: Option<SharedSoftwareTarget>,
    pub(crate) blur_scratch: Option<BlurScratch>,
}

#[derive(Default)]
struct CachedCursors {
    arrow: Option<HCURSOR>,
    hand: Option<HCURSOR>,
    text: Option<HCURSOR>,
    move_all: Option<HCURSOR>,
}

impl CachedCursors {
    fn get(&mut self, shape: CursorShape) -> Option<HCURSOR> {
        let (slot, id) = match shape {
            CursorShape::Arrow => (&mut self.arrow, IDC_ARROW),
            CursorShape::Hand => (&mut self.hand, IDC_HAND),
            CursorShape::Text => (&mut self.text, IDC_IBEAM),
            CursorShape::Move => (&mut self.move_all, IDC_SIZEALL),
        };
        if let Some(cursor) = *slot {
            return Some(cursor);
        }
        let loaded = unsafe { LoadCursorW(None, id) }.ok()?;
        *slot = Some(loaded);
        Some(loaded)
    }
}

/// 单线程内全部原生悬浮窗共享的 D2D/DWrite 基础设施；通过线程局部 `Weak` 复用，
/// 所有窗口销毁后自动释放，并行快照测试在各自测试线程上天然隔离。
pub(crate) struct SharedGraphics {
    pub(crate) d2d: ID2D1Factory,
    pub(crate) text: DWriteText,
    pub(crate) resources: RefCell<D2dResources>,
    pub(crate) software: RefCell<SharedSoftwareResources>,
    cursors: RefCell<CachedCursors>,
}

thread_local! {
    static THREAD_GRAPHICS: RefCell<Weak<SharedGraphics>> = const { RefCell::new(Weak::new()) };
}

impl SharedGraphics {
    pub(crate) fn for_current_thread() -> Result<Rc<Self>, String> {
        if let Some(existing) = THREAD_GRAPHICS.with(|slot| slot.borrow().upgrade()) {
            return Ok(existing);
        }
        let created = Rc::new(Self {
            d2d: create_d2d_factory()?,
            text: DWriteText::new()?,
            resources: RefCell::new(D2dResources::default()),
            software: RefCell::new(SharedSoftwareResources::default()),
            cursors: RefCell::new(CachedCursors::default()),
        });
        THREAD_GRAPHICS.with(|slot| *slot.borrow_mut() = Rc::downgrade(&created));
        Ok(created)
    }

    pub(crate) fn cursor(&self, shape: CursorShape) -> Option<HCURSOR> {
        self.cursors.borrow_mut().get(shape)
    }

    /// 释放当前线程上可按需重建的软件渲染目标（WARP）、模糊暂存区与宽字符缓冲。
    pub(crate) fn trim_idle_current_thread() -> bool {
        let Some(graphics) = THREAD_GRAPHICS.with(|slot| slot.borrow().upgrade()) else {
            return false;
        };
        let mut trimmed = false;
        if let Ok(mut sw) = graphics.software.try_borrow_mut() {
            if sw.target.is_some() {
                sw.target = None;
                trimmed = true;
            }
            if sw.blur_scratch.is_some() {
                sw.blur_scratch = None;
                trimmed = true;
            }
        }
        graphics.text.trim_scratch();
        trimmed
    }

    #[cfg(test)]
    pub(crate) fn has_software_target_on_current_thread() -> bool {
        THREAD_GRAPHICS
            .with(|slot| slot.borrow().upgrade())
            .is_some_and(|g| g.software.borrow().target.is_some())
    }
}

const INLINE_STACK: usize = 8;

pub(crate) struct D2dCanvas<'a> {
    target: &'a ID2D1RenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    tint_brushes: &'a mut Vec<ID2D1SolidColorBrush>,
    text: &'a DWriteText,
    factory: &'a ID2D1Factory,
    resources: &'a mut D2dResources,
    blur_scratch: Option<&'a mut Option<BlurScratch>>,
    dpi: u32,
    current_transform: Matrix3x2,
    last_color: Option<Color>,
    stack_inline: [(Matrix3x2, usize); INLINE_STACK],
    stack_len: usize,
    stack_overflow: Vec<(Matrix3x2, usize)>,
    clip_depth: usize,
}
impl<'a> D2dCanvas<'a> {
    pub(crate) fn new(
        target: &'a ID2D1RenderTarget,
        brush: &'a ID2D1SolidColorBrush,
        tint_brushes: &'a mut Vec<ID2D1SolidColorBrush>,
        text: &'a DWriteText,
        factory: &'a ID2D1Factory,
        resources: &'a mut D2dResources,
        dpi: u32,
    ) -> Self {
        Self {
            target,
            brush,
            tint_brushes,
            text,
            factory,
            resources,
            blur_scratch: None,
            dpi,
            current_transform: Matrix3x2::identity(),
            last_color: None,
            stack_inline: [(Matrix3x2::default(), 0); INLINE_STACK],
            stack_len: 0,
            stack_overflow: Vec::new(),
            clip_depth: 0,
        }
    }
    pub(crate) fn with_blur_scratch(mut self, blur_scratch: &'a mut Option<BlurScratch>) -> Self {
        self.blur_scratch = Some(blur_scratch);
        self
    }
    fn tint_brush(&mut self, index: usize, color: Color) -> Option<ID2D1SolidColorBrush> {
        let cf = color_f(color);
        while self.tint_brushes.len() <= index {
            match unsafe { self.target.CreateSolidColorBrush(&cf, None) } {
                Ok(brush) => self.tint_brushes.push(brush),
                Err(error) => {
                    eprintln!("[native-overlay] 创建文字画刷失败：{error}");
                    return None;
                }
            }
        }
        let brush = &self.tint_brushes[index];
        unsafe {
            brush.SetColor(&cf);
        }
        Some(brush.clone())
    }
    fn color(&mut self, color: Color) {
        if self.last_color == Some(color) {
            return;
        }
        self.last_color = Some(color);
        unsafe {
            self.brush.SetColor(&color_f(color));
        }
    }
    fn stroke(&mut self, stroke: Stroke) -> Option<ID2D1StrokeStyle> {
        if stroke.cap == LineCap::Flat && stroke.join == LineJoin::Miter {
            return None;
        }
        let key = (stroke.cap, stroke.join);
        if let Some(style) = self.resources.strokes.get(&key) {
            return Some(style.clone());
        }
        let cap = if stroke.cap == LineCap::Round {
            D2D1_CAP_STYLE_ROUND
        } else {
            D2D1_CAP_STYLE_FLAT
        };
        let result = unsafe {
            self.factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: cap,
                    endCap: cap,
                    dashCap: cap,
                    lineJoin: if stroke.join == LineJoin::Round {
                        D2D1_LINE_JOIN_ROUND
                    } else {
                        D2D1_LINE_JOIN_MITER
                    },
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )
        };
        match result {
            Ok(style) => {
                self.resources.strokes.insert(key, style.clone());
                Some(style)
            }
            Err(error) => {
                eprintln!("[native-overlay] 创建笔触失败：{error}");
                None
            }
        }
    }
    fn icon(&mut self, icon: &SvgIcon, filled: bool) -> Option<ID2D1PathGeometry> {
        if let Some(path) = self.resources.icons.get(&(icon.key, filled)) {
            return Some(path.clone());
        }
        let result = if filled {
            svg_path_geometry(self.factory, icon.d)
        } else {
            svg_path_geometry_stroke(self.factory, icon.d)
        };
        match result {
            Ok(path) => {
                self.resources
                    .icons
                    .insert((icon.key, filled), path.clone());
                Some(path)
            }
            Err(error) => {
                eprintln!("[native-overlay] {error}");
                None
            }
        }
    }
}
fn color_f(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}
fn rect_f(r: Rect) -> D2D_RECT_F {
    super::rect_f(r.left, r.top, r.right, r.bottom)
}
/// DirectWrite 默认把每行基线分别纵向对齐到像素；文字起点 y 是小数（滚动、伸缩动画中的弹簧值）时，
/// 各行在不同时刻跳格，滚动时文字上下抖动，靠裁剪边的首行最明显。先把起点 y 对齐到物理像素，
/// 整块文字按整像素一起移动，静止时也清晰；横向不吸附，x 保持亚像素以免横向滚动一像素一跳。
/// Canvas 的变换只有统一缩放与平移。
fn align_baseline_to_device(origin: Point, transform: &Matrix3x2, dpi: u32) -> Point {
    let px = dpi as f32 / 96.0;
    // 在 150% 等缩放下 1/px 为二进制循环小数，恰逢 .5 半像素边界时浮点尾差会导致相邻帧跳变；
    // 施加 1e-3 确定性偏置打破 .5±1e-6 对称边界，保证滚屏逐帧等距无抖动。
    let device_y = ((origin.y * transform.M22 + transform.M32) * px + 1e-3).round();
    Point::new(origin.x, (device_y / px - transform.M32) / transform.M22)
}

fn point_f(p: Point) -> D2D_POINT_2F {
    D2D_POINT_2F { x: p.x, y: p.y }
}
fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(rect),
        radiusX: radius,
        radiusY: radius,
    }
}
fn ellipse(center: Point, radius: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: point_f(center),
        radiusX: radius,
        radiusY: radius,
    }
}
impl Canvas for D2dCanvas<'_> {
    type Text = DWriteText;
    fn text(&self) -> &DWriteText {
        self.text
    }
    fn dpi(&self) -> u32 {
        self.dpi
    }
    fn save(&mut self) {
        let entry = (self.current_transform, self.clip_depth);
        if self.stack_len < INLINE_STACK {
            self.stack_inline[self.stack_len] = entry;
            self.stack_len += 1;
        } else {
            self.stack_overflow.push(entry);
        }
    }
    fn restore(&mut self) {
        let (transform, depth) = if let Some(entry) = self.stack_overflow.pop() {
            entry
        } else if self.stack_len > 0 {
            self.stack_len -= 1;
            self.stack_inline[self.stack_len]
        } else {
            panic!("Canvas save/restore must be nested");
        };
        unsafe {
            while self.clip_depth > depth {
                self.target.PopAxisAlignedClip();
                self.clip_depth -= 1;
            }
            if self.current_transform != transform {
                self.current_transform = transform;
                self.target.SetTransform(&transform);
            }
        }
    }
    fn clip_rect(&mut self, rect: Rect) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&rect_f(rect), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        self.clip_depth += 1;
    }
    fn concat_transform(&mut self, t: Transform) {
        let old = self.current_transform;
        let next = Matrix3x2 {
            M11: t.scale * old.M11,
            M12: t.scale * old.M12,
            M21: t.scale * old.M21,
            M22: t.scale * old.M22,
            M31: t.dx * old.M11 + t.dy * old.M21 + old.M31,
            M32: t.dx * old.M12 + t.dy * old.M22 + old.M32,
        };
        if next != old {
            self.current_transform = next;
            unsafe {
                self.target.SetTransform(&next);
            }
        }
    }
    fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        self.color(color);
        unsafe {
            self.target
                .FillRoundedRectangle(&rounded(rect, radius), self.brush);
        }
    }
    fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color, stroke: Stroke) {
        self.color(color);
        let style = self.stroke(stroke);
        unsafe {
            self.target.DrawRoundedRectangle(
                &rounded(rect, radius),
                self.brush,
                stroke.width,
                style.as_ref(),
            );
        }
    }
    fn fill_circle(&mut self, center: Point, radius: f32, color: Color) {
        self.color(color);
        unsafe {
            self.target
                .FillEllipse(&ellipse(center, radius), self.brush);
        }
    }
    fn stroke_circle(&mut self, center: Point, radius: f32, color: Color, stroke: Stroke) {
        self.color(color);
        let style = self.stroke(stroke);
        unsafe {
            self.target.DrawEllipse(
                &ellipse(center, radius),
                self.brush,
                stroke.width,
                style.as_ref(),
            );
        }
    }
    fn line(&mut self, from: Point, to: Point, color: Color, stroke: Stroke) {
        self.color(color);
        let style = self.stroke(stroke);
        unsafe {
            self.target.DrawLine(
                point_f(from),
                point_f(to),
                self.brush,
                stroke.width,
                style.as_ref(),
            );
        }
    }
    fn fill_icon(&mut self, icon: &SvgIcon, color: Color) {
        self.color(color);
        if let Some(path) = self.icon(icon, true) {
            unsafe {
                self.target.FillGeometry(&path, self.brush, None);
            }
        }
    }
    fn stroke_icon(&mut self, icon: &SvgIcon, color: Color, stroke: Stroke) {
        self.color(color);
        let style = self.stroke(stroke);
        if let Some(path) = self.icon(icon, false) {
            unsafe {
                self.target
                    .DrawGeometry(&path, self.brush, stroke.width, style.as_ref());
            }
        }
    }
    fn fill_path(&mut self, path: &[SvgSeg], color: Color) {
        self.color(color);
        match path_geometry(self.factory, path, true) {
            Ok(path) => unsafe {
                self.target.FillGeometry(&path, self.brush, None);
            },
            Err(error) => eprintln!("[native-overlay] {error}"),
        }
    }
    fn stroke_path(&mut self, path: &[SvgSeg], color: Color, stroke: Stroke) {
        self.color(color);
        let style = self.stroke(stroke);
        match path_geometry(self.factory, path, false) {
            Ok(path) => unsafe {
                self.target
                    .DrawGeometry(&path, self.brush, stroke.width, style.as_ref());
            },
            Err(error) => eprintln!("[native-overlay] {error}"),
        }
    }
    fn draw_text(
        &mut self,
        layout: &IDWriteTextLayout,
        origin: Point,
        color: Color,
        tint: Option<TextTint>,
    ) {
        self.color(color);
        let origin = align_baseline_to_device(origin, &self.current_transform, self.dpi);
        let range = tint.map(|t| DWRITE_TEXT_RANGE {
            startPosition: t.utf16_start,
            length: t.utf16_len,
        });
        let tint_brush = tint.and_then(|t| self.tint_brush(0, t.color));
        unsafe {
            if let (Some(brush), Some(range)) = (tint_brush.as_ref(), range) {
                if let Err(error) = layout.SetDrawingEffect(brush, range) {
                    eprintln!("[native-overlay] 设置文字淡入失败：{error}");
                }
            }
            self.target.DrawTextLayout(
                point_f(origin),
                layout,
                self.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            if let Some(range) = range {
                if let Err(error) = layout.SetDrawingEffect(None::<&IUnknown>, range) {
                    eprintln!("[native-overlay] 清除文字淡入失败：{error}");
                }
            }
        }
    }
    fn draw_text_tinted(
        &mut self,
        layout: &IDWriteTextLayout,
        origin: Point,
        color: Color,
        tints: &[TextTint],
    ) {
        self.color(color);
        let origin = align_baseline_to_device(origin, &self.current_transform, self.dpi);
        for (i, tint) in tints.iter().enumerate() {
            if let Some(brush) = self.tint_brush(i, tint.color) {
                let range = text_range(tint.utf16_start, tint.utf16_len);
                if let Err(error) = unsafe { layout.SetDrawingEffect(&brush, range) } {
                    eprintln!("[native-overlay] 设置文字颜色失败：{error}");
                }
            }
        }
        unsafe {
            self.target.DrawTextLayout(
                point_f(origin),
                layout,
                self.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            for tint in tints {
                let range = text_range(tint.utf16_start, tint.utf16_len);
                if let Err(error) = layout.SetDrawingEffect(None::<&IUnknown>, range) {
                    eprintln!("[native-overlay] 清除文字颜色失败：{error}");
                }
            }
        }
    }
    fn draw_text_blurred(
        &mut self,
        layout: &IDWriteTextLayout,
        bounds: Rect,
        offset: Point,
        color: Color,
        sigma: f32,
    ) -> Result<(), String> {
        let mut fallback = None;
        let scratch = self.blur_scratch.as_deref_mut().unwrap_or(&mut fallback);
        let (bitmap, destination) = blurred_text_bitmap(
            self.target,
            self.factory,
            scratch,
            layout,
            &rect_f(bounds),
            (offset.x, offset.y),
            &color_f(color),
            sigma,
        )
        .map_err(|e| e.to_string())?;
        unsafe {
            self.target.DrawBitmap(
                &bitmap,
                Some(&destination),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        Ok(())
    }
}

fn blurred_text_bitmap(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    scratch: &mut Option<BlurScratch>,
    layout: &IDWriteTextLayout,
    flow: &D2D_RECT_F,
    offset: (f32, f32),
    color: &D2D1_COLOR_F,
    sigma: f32,
) -> windows::core::Result<(ID2D1Bitmap, D2D_RECT_F)> {
    const PAD: f32 = 18.0;
    unsafe {
        let (mut dpi_x, mut dpi_y) = (96.0, 96.0);
        target.GetDpi(&mut dpi_x, &mut dpi_y);
        let scale = dpi_x / 96.0;
        let width = ((flow.right - flow.left + 2.0 * PAD) * scale).ceil() as u32;
        let height = ((flow.bottom - flow.top + 2.0 * PAD) * scale).ceil() as u32;
        let (w_i32, h_i32) = (width as i32, height as i32);
        let entry = match scratch.as_mut() {
            Some(existing) => {
                if existing.dib.width != w_i32 || existing.dib.height != h_i32 {
                    existing.dib = Dib::create(w_i32, h_i32)
                        .ok_or_else(windows::core::Error::from_win32)?;
                }
                existing.target.SetDpi(dpi_x, dpi_x);
                existing.brush.SetColor(color);
                existing
            }
            None => {
                let dib =
                    Dib::create(w_i32, h_i32).ok_or_else(windows::core::Error::from_win32)?;
                let dc_target = create_dc_render_target(factory, dpi_x)?;
                let brush = dc_target.CreateSolidColorBrush(color, None)?;
                scratch.insert(BlurScratch {
                    dib,
                    target: dc_target,
                    brush,
                })
            }
        };
        entry.target.BindDC(
            entry.dib.dc(),
            &RECT {
                left: 0,
                top: 0,
                right: w_i32,
                bottom: h_i32,
            },
        )?;
        entry.target.BeginDraw();
        entry.target.Clear(Some(&color_f(Color::TRANSPARENT)));
        entry.target.DrawTextLayout(
            D2D_POINT_2F {
                x: PAD + offset.0,
                y: PAD + offset.1,
            },
            layout,
            &entry.brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        if let Err(error) = entry.target.EndDraw(None, None) {
            if error.code() == RECREATE_TARGET {
                *scratch = None;
            }
            return Err(error);
        }
        // BGRA 与 RGBA 的通道顺序不影响逐通道卷积；保留预乘 alpha 避免黑边。
        let blurred = sayit_overlay_core::blur::fast_blur_premultiplied(
            entry.dib.pixels().to_vec(),
            width,
            height,
            sigma * scale,
        )
        .expect("DIB byte length matches its dimensions");
        let bitmap = target.CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(blurred.as_ptr().cast()),
            width * 4,
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi_x,
                dpiY: dpi_y,
            },
        )?;
        Ok((
            bitmap,
            super::rect_f(
                flow.left - PAD,
                flow.top - PAD,
                flow.left - PAD + width as f32 / scale,
                flow.top - PAD + height as f32 / scale,
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::create_d2d_factory;
    use super::*;

    fn style() -> TextStyle<'static> {
        TextStyle {
            family: FontFamily::SystemUi,
            size: 14.0,
            weight: 400,
            align: TextAlign::Leading,
            paragraph: ParagraphAlign::Near,
            wrap: true,
            line_spacing: None,
        }
    }
    fn target(d2d: &ID2D1Factory, dib: &Dib) -> ID2D1DCRenderTarget {
        let target = create_dc_render_target(d2d, 96.0).unwrap();
        unsafe {
            target
                .BindDC(
                    dib.dc(),
                    &RECT {
                        left: 0,
                        top: 0,
                        right: dib.width,
                        bottom: dib.height,
                    },
                )
                .unwrap();
        }
        target
    }
    #[test]
    fn native_d2d_text_cache_keeps_wrap_spacing_and_alignment_independent() {
        let text = DWriteText::new().unwrap();
        let base = style();
        let line = "这是一段用来检查换行的文字";
        let wrapped = text.layout(line, &base, 40.0, 1000.0).unwrap();
        assert!(text.metrics(&wrapped).line_count > 1);
        let unwrapped = text
            .layout(
                line,
                &TextStyle {
                    wrap: false,
                    ..base
                },
                40.0,
                1000.0,
            )
            .unwrap();
        assert_eq!(text.metrics(&unwrapped).line_count, 1);
        let wrapped_again = text.layout(line, &base, 40.0, 1000.0).unwrap();
        assert_eq!(text.metrics(&wrapped), text.metrics(&wrapped_again));
        let uniform = text
            .layout(
                line,
                &TextStyle {
                    line_spacing: Some(UniformLineSpacing {
                        height: 25.0,
                        baseline: 20.0,
                    }),
                    ..base
                },
                40.0,
                1000.0,
            )
            .unwrap();
        let metrics = text.metrics(&uniform);
        assert!((metrics.height - metrics.line_count as f32 * 25.0).abs() < 0.01);
        assert_eq!(text.formats.borrow().len(), 1);
        for other in [
            TextStyle { size: 16.0, ..base },
            TextStyle {
                weight: 600,
                ..base
            },
            TextStyle {
                align: TextAlign::Center,
                ..base
            },
            TextStyle {
                paragraph: ParagraphAlign::Center,
                ..base
            },
            TextStyle {
                family: FontFamily::Named("Segoe UI"),
                ..base
            },
        ] {
            assert!(text.layout("x", &other, 100.0, 100.0).is_some());
        }
        assert_eq!(text.formats.borrow().len(), 6);
    }
    #[test]
    fn native_d2d_tint_is_removed_from_cached_layout_after_drawing() {
        let d2d = create_d2d_factory().unwrap();
        let text = DWriteText::new().unwrap();
        let dib = Dib::create(160, 64).unwrap();
        let target = target(&d2d, &dib);
        let brush = unsafe {
            target
                .CreateSolidColorBrush(&color_f(Color::TRANSPARENT), None)
                .unwrap()
        };
        let layout = text.layout("淡入文字", &style(), 150.0, 60.0).unwrap();
        let mut resources = D2dResources::default();
        let mut tint_brushes = Vec::new();
        let white = Color::new(1.0, 1.0, 1.0, 1.0);
        let mut frames = Vec::new();
        for tint in [
            Some(TextTint {
                utf16_start: 0,
                utf16_len: 4,
                color: Color::new(1.0, 1.0, 1.0, 0.2),
            }),
            None,
            None,
        ] {
            unsafe {
                target.BeginDraw();
                target.Clear(Some(&color_f(Color::TRANSPARENT)));
            }
            D2dCanvas::new(&target, &brush, &mut tint_brushes, &text, &d2d, &mut resources, 96).draw_text(
                &layout,
                Point::new(0.0, 0.0),
                white,
                tint,
            );
            unsafe {
                target.EndDraw(None, None).unwrap();
            }
            frames.push(dib.pixels().to_vec());
        }
        assert_ne!(frames[0], frames[1]);
        assert_eq!(frames[1], frames[2]);
        let alpha: u64 = frames[1].chunks_exact(4).map(|p| p[3] as u64).sum();
        let faint: u64 = frames[0].chunks_exact(4).map(|p| p[3] as u64).sum();
        assert!(alpha > faint * 3);
    }
    #[test]
    fn text_baseline_lands_on_whole_physical_pixels() {
        // 150% 缩放，外层平移、整体再放大 2 倍：纵向落点换算到物理像素必须是整数。
        let transform = Matrix3x2 {
            M11: 2.0,
            M12: 0.0,
            M21: 0.0,
            M22: 2.0,
            M31: 2.3,
            M32: 1.1,
        };
        let aligned = align_baseline_to_device(Point::new(10.37, 7.91), &transform, 144);
        let device_y = (aligned.y * 2.0 + transform.M32) * 1.5;
        assert!((device_y - device_y.round()).abs() < 1e-3, "{device_y}");
        // 只移动不足一个物理像素，横向不动。
        assert!((aligned.y - 7.91).abs() <= 0.5 / 3.0 + 1e-4);
        assert_eq!(aligned.x, 10.37);
    }
    #[test]
    fn native_d2d_canvas_restores_transform_clip_and_draws_cached_and_dynamic_paths() {
        let d2d = create_d2d_factory().unwrap();
        let text = DWriteText::new().unwrap();
        let dib = Dib::create(100, 100).unwrap();
        let target = target(&d2d, &dib);
        let brush = unsafe {
            target
                .CreateSolidColorBrush(&color_f(Color::TRANSPARENT), None)
                .unwrap()
        };
        let mut resources = D2dResources::default();
        let mut tint_brushes = Vec::new();
        let white = Color::new(1.0, 1.0, 1.0, 1.0);
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&color_f(Color::TRANSPARENT)));
        }
        let mut canvas = D2dCanvas::new(&target, &brush, &mut tint_brushes, &text, &d2d, &mut resources, 96);
        assert_eq!(canvas.dpi(), 96);
        canvas.save();
        canvas.clip_rect(Rect::new(0.0, 0.0, 40.0, 40.0));
        canvas.concat_transform(Transform {
            scale: 2.0,
            dx: 5.0,
            dy: 6.0,
        });
        canvas.save();
        canvas.concat_transform(Transform {
            scale: 0.5,
            dx: 3.0,
            dy: 4.0,
        });
        let mut matrix = Matrix3x2::default();
        unsafe {
            target.GetTransform(&mut matrix);
        }
        assert_eq!(
            (matrix.M11, matrix.M22, matrix.M31, matrix.M32),
            (1.0, 1.0, 11.0, 14.0)
        );
        canvas.restore();
        let icon = SvgIcon {
            key: "regression-triangle",
            d: "M1 1L8 1L4 8Z",
        };
        canvas.fill_icon(&icon, white);
        canvas.stroke_icon(&icon, white, Stroke::round(1.0));
        canvas.stroke_path(
            &[
                SvgSeg::Move(1.0, 1.0),
                SvgSeg::Arc {
                    x: 10.0,
                    y: 10.0,
                    rx: 9.0,
                    ry: 9.0,
                    rotation: 0.0,
                    large: false,
                    sweep: true,
                },
            ],
            white,
            Stroke::plain(1.0),
        );
        canvas.restore();
        unsafe {
            target.GetTransform(&mut matrix);
        }
        assert_eq!(matrix, Matrix3x2::identity());
        canvas.fill_circle(Point::new(80.0, 80.0), 4.0, white);
        let layout = text.layout("模糊", &style(), 40.0, 30.0).unwrap();
        canvas
            .draw_text_blurred(
                &layout,
                Rect::new(50.0, 45.0, 90.0, 75.0),
                Point::new(0.0, 0.0),
                white,
                2.0,
            )
            .unwrap();
        drop(canvas);
        unsafe {
            target.EndDraw(None, None).unwrap();
        }
        assert_eq!(resources.icons.len(), 2);
        assert_eq!(resources.strokes.len(), 1);
        assert!(dib.pixels().chunks_exact(4).any(|p| p[3] != 0));
        let center_alpha = dib.pixels()[(80 * 100 + 80) * 4 + 3];
        assert_eq!(center_alpha, 255, "restore 必须移除裁剪和缩放");
    }

    #[test]
    fn baseline_alignment_steps_uniformly_at_150_percent_dpi() {
        // 150% 缩放下 23 DIP 行高对应 34.5px 半整数，连续整像素滚屏时每步增量必须严格为 -1px。
        let id = Matrix3x2::identity();
        let dpi = 144u32;
        let scale = dpi as f32 / 96.0;
        let mut prev_px: Option<i32> = None;
        for step in 0..12 {
            let scroll_y = step as f32 / scale;
            let origin = Point::new(16.0, 44.0 + 23.0 - scroll_y);
            let aligned = align_baseline_to_device(origin, &id, dpi);
            let aligned_px = (aligned.y * scale).round() as i32;
            if let Some(prev) = prev_px {
                assert_eq!(aligned_px, prev - 1, "step {step} 不得出现 0px 或 2px 抖动");
            }
            prev_px = Some(aligned_px);
        }
    }
}
