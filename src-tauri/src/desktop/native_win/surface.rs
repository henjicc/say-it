use super::gpu::{GpuPresentation, GpuSurface};
#[cfg(test)]
use super::test_seams;
use super::{create_dc_render_target, rect_f, rgba, Dib, RECREATE_TARGET};
use sayit_overlay_core::geom::Rect;
use std::rc::Rc;
use windows::core::Interface;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_ALIASED,
};
#[cfg(test)]
use windows::Win32::Graphics::Gdi::GdiFlush;
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::UI::WindowsAndMessaging::{
    ShowWindow, UpdateLayeredWindow, UpdateLayeredWindowIndirect, SW_SHOWNOACTIVATE, ULW_ALPHA,
    UPDATELAYEREDWINDOWINFO,
};

/// 分层窗口的 D2D 渲染面：管理 DIB、DC 渲染目标与 UpdateLayeredWindow 上屏。
pub(crate) struct LayeredSurface {
    hwnd: HWND,
    dib: Option<Rc<Dib>>,
    target: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    tint_brushes: Vec<ID2D1SolidColorBrush>,
    /// UpdateLayeredWindow 不会把从未显示过的窗口摆上屏幕；
    /// 首次渲染后必须显式 ShowWindow 一次。
    shown: bool,
    /// 当前 DIB 像素是否已提交给 DWM；为 true 时静态过渡帧可传 `hdcSrc = NULL` 零拷贝更新位置与透明度。
    uploaded: bool,
    /// 上一帧在 DIB 内实际绘制的物理像素矩形；与本帧脏区求并集后即可只清空、重绘并上传局部脏区。
    last_dirty_px: Option<RECT>,
    /// 离屏模式下最近一次本应上屏的参数；隐藏后清空，表示窗口不可见。
    #[cfg(test)]
    presented: Option<test_seams::Presented>,
    /// 累计渲染尝试次数（含失败）；与 `presented.frame` 不等说明最近一次渲染没有出帧。
    #[cfg(test)]
    frames: u64,
}

impl LayeredSurface {
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            dib: None,
            target: None,
            brush: None,
            tint_brushes: Vec::new(),
            shown: false,
            uploaded: false,
            last_dirty_px: None,
            #[cfg(test)]
            presented: None,
            #[cfg(test)]
            frames: 0,
        }
    }

    /// 隐藏窗口并立刻释放 DIB 像素内存，下次上屏时按需重建并重新 ShowWindow 一次。
    pub(crate) fn mark_hidden(&mut self) {
        self.shown = false;
        self.uploaded = false;
        self.last_dirty_px = None;
        self.dib = None;
        #[cfg(test)]
        {
            self.presented = None;
        }
    }

    /// 离屏模式下最近一帧的上屏参数与 DIB 像素副本；窗口隐藏或尚未上屏时为 None。
    #[cfg(test)]
    pub(crate) fn capture(&self) -> Option<test_seams::Capture> {
        let presented = self.presented?;
        let dib = self.dib.as_ref()?;
        // 读 DIB 前把 GDI 批处理刷到位图，保证拿到的是完整的最近一帧。
        unsafe {
            let _ = GdiFlush();
        }
        Some(test_seams::Capture {
            presented,
            rendered: self.frames,
            pixels: dib.pixels().to_vec(),
        })
    }

    /// DPI 变化后物理尺寸改变，强制重建 DIB。
    pub(crate) fn discard_dib(&mut self) {
        self.dib = None;
        self.uploaded = false;
        self.last_dirty_px = None;
    }

    fn ensure_target(&mut self, d2d: &ID2D1Factory, dpi: u32, log_tag: &str) -> bool {
        if self.target.is_some() {
            return true;
        }
        let target = create_dc_render_target(d2d, dpi as f32);
        match target {
            Ok(target) => {
                let brush =
                    unsafe { target.CreateSolidColorBrush(&rgba(0.0, 0.0, 0.0, 0.0), None) };
                match brush {
                    Ok(brush) => {
                        self.brush = Some(brush);
                        self.target = Some(target);
                        true
                    }
                    Err(error) => {
                        eprintln!("[{log_tag}] 创建画刷失败：{error}");
                        false
                    }
                }
            }
            Err(error) => {
                eprintln!("[{log_tag}] 创建 D2D 渲染目标失败：{error}");
                false
            }
        }
    }

    /// 仅绘制到 DIB，返回独立持有缓冲的上屏请求；调用方释放状态借用后执行 present。
    /// 离屏测试在此记录参数，不产生上屏请求。
    /// 坐标与尺寸为物理像素；D2D 内按 dpi 折算成 DIP，constant_alpha 乘到整窗不透明度上。
    pub(crate) fn draw_frame(
        &mut self,
        d2d: &ID2D1Factory,
        dpi: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
        dirty_dip: Option<Rect>,
        log_tag: &str,
        draw: impl FnOnce(&ID2D1RenderTarget, &ID2D1SolidColorBrush, &mut Vec<ID2D1SolidColorBrush>),
    ) -> Option<Presentation> {
        #[cfg(test)]
        {
            self.frames += 1;
        }
        let mut dib_recreated = false;
        if self
            .dib
            .as_ref()
            .map_or(true, |dib| dib.width != width || dib.height != height)
        {
            self.dib = Dib::create(width, height).map(Rc::new);
            self.uploaded = false;
            self.last_dirty_px = None;
            dib_recreated = true;
        }
        if !self.ensure_target(d2d, dpi, log_tag) {
            return None;
        }
        // COM 克隆只增加引用计数、HDC 可复制；局部值不借用 self，
        // 允许 EndDraw 失败时就地丢弃渲染目标。
        let (dib_dc, dib_width, dib_height, target, brush) = {
            let (Some(dib), Some(target), Some(brush)) = (&self.dib, &self.target, &self.brush)
            else {
                return None;
            };
            (
                dib.dc(),
                dib.width,
                dib.height,
                target.clone(),
                brush.clone(),
            )
        };
        let render_target: ID2D1RenderTarget = target.cast().ok()?;
        let rect = RECT {
            left: 0,
            top: 0,
            right: dib_width,
            bottom: dib_height,
        };
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let curr_dirty_px = dirty_dip.and_then(|r| dirty_rect_px(r, scale, dib_width, dib_height));
        // 已有完整 DIB 且上下两帧都有紧凑脏区时，只清空与重绘两帧并集（超出 80% 面积则退回全窗）。
        let partial_px = if !dib_recreated && self.uploaded {
            match (self.last_dirty_px, curr_dirty_px) {
                (Some(prev), Some(curr)) => {
                    let merged = union_px_rect(prev, curr);
                    let area =
                        (merged.right - merged.left) as i64 * (merged.bottom - merged.top) as i64;
                    let total = dib_width as i64 * dib_height as i64;
                    (area > 0 && area * 5 < total * 4).then_some(merged)
                }
                _ => None,
            }
        } else {
            None
        };
        unsafe {
            target.SetDpi(dpi as f32, dpi as f32);
            if let Err(error) = target.BindDC(dib_dc, &rect) {
                eprintln!("[{log_tag}] 绑定绘制 DC 失败：{error}");
                return None;
            }
            target.BeginDraw();
            if let Some(dirty) = partial_px {
                let clip = rect_f(
                    dirty.left as f32 / scale,
                    dirty.top as f32 / scale,
                    dirty.right as f32 / scale,
                    dirty.bottom as f32 / scale,
                );
                target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                target.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                draw(&render_target, &brush, &mut self.tint_brushes);
                target.PopAxisAlignedClip();
            } else {
                target.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                draw(&render_target, &brush, &mut self.tint_brushes);
            }
            match target.EndDraw(None, None) {
                Ok(()) => {}
                Err(error) if error.code() == RECREATE_TARGET => {
                    self.target = None;
                    self.brush = None;
                    self.tint_brushes.clear();
                    self.last_dirty_px = None;
                    return None;
                }
                Err(error) => {
                    eprintln!("[{log_tag}] 结束绘制失败：{error}");
                    self.last_dirty_px = None;
                    return None;
                }
            }
            self.last_dirty_px = curr_dirty_px;
            #[cfg(test)]
            if test_seams::offscreen() {
                self.uploaded = true;
                self.presented = Some(test_seams::Presented {
                    x,
                    y,
                    width,
                    height,
                    alpha: constant_alpha,
                    frame: self.frames,
                });
                return None;
            }
            let show = !self.shown;
            let ulw_dirty = (!show && self.uploaded).then_some(partial_px).flatten();
            self.shown = true;
            self.uploaded = true;
            Some(Presentation {
                hwnd: self.hwnd,
                dib: self.dib.as_ref()?.clone(),
                x,
                y,
                width,
                height,
                constant_alpha,
                show,
                pixels_unchanged: false,
                dirty: ulw_dirty,
            })
        }
    }

    /// 复用已有 DIB 上屏（跳过 D2D 重绘），用于尺寸与内容未变、仅位置或透明度变化的帧。
    /// 返回 `None` 表示缓存尺寸不匹配需要完整重绘；`Some(None)` 表示离屏测试已更新上屏参数。
    pub(crate) fn present_cached(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
    ) -> Option<Option<Presentation>> {
        let dib = self.dib.as_ref()?;
        if dib.width != width || dib.height != height {
            return None;
        }
        #[cfg(test)]
        {
            self.frames += 1;
            if test_seams::offscreen() {
                self.presented = Some(test_seams::Presented {
                    x,
                    y,
                    width,
                    height,
                    alpha: constant_alpha,
                    frame: self.frames,
                });
                return Some(None);
            }
        }
        let show = !self.shown;
        let pixels_unchanged = self.shown && self.uploaded;
        self.shown = true;
        self.uploaded = true;
        Some(Some(Presentation {
            hwnd: self.hwnd,
            dib: dib.clone(),
            x,
            y,
            width,
            height,
            constant_alpha,
            show,
            pixels_unchanged,
            dirty: None,
        }))
    }
}

fn dirty_rect_px(rect: Rect, scale: f32, width: i32, height: i32) -> Option<RECT> {
    if ![rect.left, rect.top, rect.right, rect.bottom]
        .into_iter()
        .all(f32::is_finite)
        || width <= 0
        || height <= 0
    {
        return None;
    }
    const PAD_PX: i32 = 2;
    let left = ((rect.left * scale).floor() as i32 - PAD_PX).clamp(0, width);
    let top = ((rect.top * scale).floor() as i32 - PAD_PX).clamp(0, height);
    let right = ((rect.right * scale).ceil() as i32 + PAD_PX).clamp(0, width);
    let bottom = ((rect.bottom * scale).ceil() as i32 + PAD_PX).clamp(0, height);
    (right > left && bottom > top).then_some(RECT {
        left,
        top,
        right,
        bottom,
    })
}

fn union_px_rect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// 统一的原生窗口表面：按窗口特性选择 DirectComposition GPU 合成或分层软件表面。
pub(crate) enum OverlaySurface {
    Software(LayeredSurface),
    Gpu(GpuSurface),
}

impl OverlaySurface {
    pub(crate) fn software(hwnd: HWND) -> Self {
        Self::Software(LayeredSurface::new(hwnd))
    }

    pub(crate) fn gpu(surface: GpuSurface) -> Self {
        Self::Gpu(surface)
    }

    pub(crate) fn mark_hidden(&mut self) {
        match self {
            Self::Software(s) => s.mark_hidden(),
            Self::Gpu(s) => s.mark_hidden(),
        }
    }

    pub(crate) fn discard_dib(&mut self) {
        match self {
            Self::Software(s) => s.discard_dib(),
            Self::Gpu(s) => s.discard_dib(),
        }
    }

    pub(crate) fn invalidate_bounds(&mut self) {
        if let Self::Gpu(s) = self {
            s.invalidate_bounds();
        }
    }

    #[cfg(test)]
    pub(crate) fn capture(&self) -> Option<test_seams::Capture> {
        match self {
            Self::Software(s) => s.capture(),
            Self::Gpu(_) => None,
        }
    }

    pub(crate) fn draw_frame(
        &mut self,
        d2d: &ID2D1Factory,
        dpi: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
        dirty_dip: Option<Rect>,
        log_tag: &str,
        draw: impl FnOnce(&ID2D1RenderTarget, &ID2D1SolidColorBrush, &mut Vec<ID2D1SolidColorBrush>),
    ) -> Option<SurfacePresentation> {
        match self {
            Self::Software(s) => s
                .draw_frame(
                    d2d,
                    dpi,
                    x,
                    y,
                    width,
                    height,
                    constant_alpha,
                    dirty_dip,
                    log_tag,
                    draw,
                )
                .map(SurfacePresentation::Software),
            Self::Gpu(s) => s
                .draw_frame(d2d, dpi, x, y, width, height, constant_alpha, log_tag, draw)
                .map(SurfacePresentation::Gpu),
        }
    }

    pub(crate) fn present_cached(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
    ) -> Option<Option<SurfacePresentation>> {
        match self {
            Self::Software(s) => s
                .present_cached(x, y, width, height, constant_alpha)
                .map(|p| p.map(SurfacePresentation::Software)),
            Self::Gpu(s) => s
                .present_cached(x, y, width, height, constant_alpha)
                .map(|p| Some(SurfacePresentation::Gpu(p))),
        }
    }
}

pub(crate) enum SurfacePresentation {
    Software(Presentation),
    Gpu(GpuPresentation),
}

impl SurfacePresentation {
    pub(crate) fn present(self, log_tag: &str) {
        match self {
            Self::Software(p) => p.present(log_tag),
            Self::Gpu(p) => p.present(log_tag),
        }
    }
}

/// 持有当帧 DIB，允许 ShowWindow / ULW 重入后重建下一帧缓冲而不悬空。
/// 此值不借用窗口状态；只能在状态借用结束后上屏。
pub(crate) struct Presentation {
    hwnd: HWND,
    dib: Rc<Dib>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    constant_alpha: u8,
    show: bool,
    pixels_unchanged: bool,
    dirty: Option<RECT>,
}
impl Presentation {
    pub(crate) fn present(self, log_tag: &str) {
        let Self {
            hwnd,
            dib,
            x,
            y,
            width,
            height,
            constant_alpha,
            show,
            pixels_unchanged,
            dirty,
        } = self;
        unsafe {
            let destination = POINT { x, y };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: constant_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            // 先 ShowWindow 再提交内容：对 SW_HIDE 过的窗口调用 UpdateLayeredWindow
            // 可能直接失败，若把 ShowWindow 放在 ULW 之后会永远卡在「窗口仍隐藏、
            // shown 标志未置位、每次渲染都失败」的死循环里。
            if show {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let result = if pixels_unchanged && !show {
                // 像素未变且已上传给 DWM：传空 hdcSrc 仅更新坐标与整窗透明度，跳过位图拷贝。
                UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&destination),
                    None,
                    HDC::default(),
                    None,
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            } else if let Some(dirty_rect) = dirty.filter(|_| !show) {
                let size = SIZE {
                    cx: width,
                    cy: height,
                };
                let origin = POINT { x: 0, y: 0 };
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: HDC::default(),
                    pptDst: &destination,
                    psize: &size,
                    hdcSrc: dib.dc(),
                    pptSrc: &origin,
                    crKey: COLORREF(0),
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &dirty_rect,
                };
                UpdateLayeredWindowIndirect(hwnd, &info).ok()
            } else {
                let size = SIZE {
                    cx: width,
                    cy: height,
                };
                let origin = POINT { x: 0, y: 0 };
                UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&destination),
                    Some(&size),
                    dib.dc(),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            };
            if let Err(error) = result {
                eprintln!("[{log_tag}] 上屏失败：{error}");
                return;
            }
        }
    }
}
