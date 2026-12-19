//! Windows 原生分层窗口的共享基础设施。
//!
//! 全部原生悬浮窗共用唯一一条高优先级 Win32 UI 线程与一套 Direct2D/DirectWrite
//! 共享图形资源；本模块只承载与业务无关的部分，窗口样式取自各窗口的 `OverlaySpec`，
//! 绘制内容与鼠标交互在 overlay-core 的模型里。

#![cfg(windows)]

#[cfg(test)]
pub(crate) mod answer;
#[cfg(test)]
pub(crate) mod candidate;
pub(crate) mod d2d;
mod gpu;
pub(crate) mod host;
pub(crate) mod monitor;
pub(crate) mod spout;
#[cfg(test)]
pub(crate) mod indicator;
#[cfg(test)]
pub(crate) mod orb;
#[cfg(test)]
pub(crate) mod orb_menu;
#[cfg(test)]
pub(crate) mod subtitle;
mod surface;
pub(crate) use surface::OverlaySurface;
#[cfg(test)]
mod snapshot;

use sayit_overlay_core::svg::{parse_svg_path, SvgSeg};
use std::ffi::c_void;
use std::time::Instant;
use windows::core::{w, HRESULT, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_WINDING,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::WM_USER;

/// EndDraw 返回的设备丢失错误码：丢弃渲染目标，下一帧重建。
pub(crate) const RECREATE_TARGET: HRESULT = HRESULT(0x8899000Cu32 as i32);

/// 命令入队后投递给共享 UI 线程消息窗的唤醒消息。
pub(crate) const WM_COMMAND_QUEUED: u32 = WM_USER + 0x0101;

/// 共享高精度帧节拍投递给窗口的普通优先级用户消息（区别于最低优先级的 WM_TIMER，
/// 不会被连续 WM_MOUSEMOVE / WM_MOUSEWHEEL 饿死导致掉帧）。
pub(crate) const WM_FRAME_TICK: u32 = WM_USER + 0x0102;

/// 请求共享 UI 线程在无动画时立即回收闲置渲染目标、DIB 与隐藏 GPU 设备。
pub(crate) const WM_IDLE_TRIM: u32 = WM_USER + 0x0103;

/// 预乘 alpha 颜色。
pub(crate) const fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r * a,
        g: g * a,
        b: b * a,
        a,
    }
}

pub(crate) const fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

/// 悬浮窗动画计时的唯一时钟入口：生产恒为 `Instant::now()`；测试线程可用
/// `test_seams::set_now` 固定当前时刻，让动画只随注入的帧时刻推进。
pub(crate) fn overlay_now() -> Instant {
    #[cfg(test)]
    if let Some(now) = test_seams::now() {
        return now;
    }
    Instant::now()
}

/// 建窗时使用的系统 DPI；测试线程的 DPI 覆盖同样作用于此，保证首次布局与渲染一致。
pub(crate) fn system_dpi() -> u32 {
    #[cfg(test)]
    if let Some(dpi) = test_seams::dpi() {
        return dpi;
    }
    unsafe { GetDpiForSystem() }
}

/// 窗口当前 DPI，失败时退回系统 DPI。
pub(crate) fn window_dpi(hwnd: HWND) -> u32 {
    #[cfg(test)]
    if let Some(dpi) = test_seams::dpi() {
        return dpi;
    }
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            GetDpiForSystem()
        } else {
            dpi
        }
    }
}

/// 内存 DC + 顶向下 32bpp DIB section。GDI 句柄用 Drop 释放，
/// 重复 show/hide 与尺寸重建不得泄漏。
pub(crate) struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *const u8,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Dib {
    pub(crate) fn create(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // 负数表示顶向下，与 D2D 坐标方向一致。
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => bitmap,
                Err(_) => {
                    let _ = DeleteDC(dc);
                    return None;
                }
            };
            let old = SelectObject(dc, bitmap);
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    pub(crate) fn dc(&self) -> HDC {
        self.dc
    }

    /// 顶向下、预乘 alpha 的 BGRA 像素；调用方须先完成 D2D EndDraw。
    pub(crate) fn pixels(&self) -> &[u8] {
        // CreateDIBSection 成功后像素区由 bitmap 持有，借用不超过 Dib 生命周期。
        unsafe {
            std::slice::from_raw_parts(self.bits, self.width as usize * self.height as usize * 4)
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 悬浮窗的动画不能排在后台工作后面：听写期间往往同时在跑本地 ASR/OCR/截图推理，
/// 提高到 HIGHEST 确保每帧 <1ms 的绘制与节拍不被后台线程池挤掉帧，且空闲时阻塞不占 CPU。
pub(crate) fn raise_overlay_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    if let Err(error) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) } {
        eprintln!("[native-overlay] 调高绘制线程优先级失败：{error}");
    }
}

/// 主画布与临时特效画布共用软件渲染，避免为小窗口加载 GPU 设备和驱动。
pub(crate) fn create_dc_render_target(
    d2d: &ID2D1Factory,
    dpi: f32,
) -> windows::core::Result<ID2D1DCRenderTarget> {
    unsafe {
        d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        })
    }
}

/// 把 SVG path 的 d 字符串构建成 D2D 路径几何体（设备无关资源，可跨帧复用）。
pub(crate) fn svg_path_geometry(d2d: &ID2D1Factory, d: &str) -> Result<ID2D1PathGeometry, String> {
    build_svg_path_geometry(d2d, d, true)
}

/// 描边用途的 SVG 路径几何体：图形保持开放不闭合，供 DrawGeometry 描边。
/// lucide 图标都是 stroke 风格——若按填充语义闭合图形，X、箭头等开放路径
/// 会多出一条首尾相连的回连线。
pub(crate) fn svg_path_geometry_stroke(
    d2d: &ID2D1Factory,
    d: &str,
) -> Result<ID2D1PathGeometry, String> {
    build_svg_path_geometry(d2d, d, false)
}

fn build_svg_path_geometry(
    d2d: &ID2D1Factory,
    d: &str,
    filled: bool,
) -> Result<ID2D1PathGeometry, String> {
    let segments = parse_svg_path(d)?;
    path_geometry(d2d, &segments, filled)
}

pub(crate) fn path_geometry(
    d2d: &ID2D1Factory,
    segments: &[SvgSeg],
    filled: bool,
) -> Result<ID2D1PathGeometry, String> {
    let geometry = unsafe { d2d.CreatePathGeometry() }
        .map_err(|error| format!("创建路径几何体失败：{error}"))?;
    let sink =
        unsafe { geometry.Open() }.map_err(|error| format!("打开路径几何体失败：{error}"))?;
    unsafe {
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        let mut figure_open = false;
        for &segment in segments {
            match segment {
                SvgSeg::Move(x, y) => {
                    if figure_open {
                        sink.EndFigure(if filled {
                            D2D1_FIGURE_END_CLOSED
                        } else {
                            D2D1_FIGURE_END_OPEN
                        });
                    }
                    sink.BeginFigure(
                        D2D_POINT_2F { x, y },
                        if filled {
                            D2D1_FIGURE_BEGIN_FILLED
                        } else {
                            D2D1_FIGURE_BEGIN_HOLLOW
                        },
                    );
                    figure_open = true;
                }
                SvgSeg::Line(x, y) => sink.AddLine(D2D_POINT_2F { x, y }),
                SvgSeg::Bezier(c1x, c1y, c2x, c2y, x, y) => {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: D2D_POINT_2F { x: c1x, y: c1y },
                        point2: D2D_POINT_2F { x: c2x, y: c2y },
                        point3: D2D_POINT_2F { x, y },
                    });
                }
                SvgSeg::Arc {
                    x,
                    y,
                    rx,
                    ry,
                    rotation,
                    large,
                    sweep,
                } => {
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F { x, y },
                        size: D2D_SIZE_F {
                            width: rx,
                            height: ry,
                        },
                        rotationAngle: rotation,
                        sweepDirection: if sweep {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    });
                }
                SvgSeg::Close => {
                    if figure_open {
                        sink.EndFigure(if filled {
                            D2D1_FIGURE_END_CLOSED
                        } else {
                            D2D1_FIGURE_END_OPEN
                        });
                        figure_open = false;
                    }
                }
            }
        }
        if figure_open {
            sink.EndFigure(if filled {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        sink.Close()
            .map_err(|error| format!("关闭路径几何体失败：{error}"))?;
    }
    Ok(geometry)
}

pub(crate) fn create_d2d_factory() -> Result<ID2D1Factory, String> {
    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
        .map_err(|error| format!("创建 D2D 工厂失败：{error}"))
}

pub(crate) fn create_dwrite_factory() -> Result<IDWriteFactory, String> {
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
        .map_err(|error| format!("创建 DirectWrite 工厂失败：{error}"))
}

/// 带字重的文字格式（字幕正文字重 600）。
pub(crate) fn create_text_format_weight(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    centered: bool,
    vertical_center: bool,
) -> Result<IDWriteTextFormat, String> {
    let family_wide: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let format = dwrite
            .CreateTextFormat(
                PCWSTR(family_wide.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )
            .map_err(|error| format!("创建文字格式失败：{error}"))?;
        let _ = format.SetTextAlignment(if centered {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = format.SetParagraphAlignment(if vertical_center {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        Ok(format)
    }
}

/// 只服务测试的接缝：时钟、DPI 与离屏上屏开关。全部是线程局部的——窗口属于
/// 创建它的测试线程，并行测试互不干扰；未设置时一律走生产路径。
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
        static DPI: Cell<Option<u32>> = const { Cell::new(None) };
        static OFFSCREEN: Cell<bool> = const { Cell::new(false) };
    }

    /// 离屏模式下一帧本应交给 UpdateLayeredWindow 的参数（物理像素）。
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Presented {
        pub(crate) x: i32,
        pub(crate) y: i32,
        pub(crate) width: i32,
        pub(crate) height: i32,
        pub(crate) alpha: u8,
        /// 出这一帧的渲染尝试序号（从 1 开始）。
        pub(crate) frame: u64,
    }

    /// 截取结果：上屏参数 + 顶向下、预乘 alpha 的 BGRA 像素。
    pub(crate) struct Capture {
        pub(crate) presented: Presented,
        /// 截取时渲染面累计的渲染尝试次数；大于 `presented.frame` 表示之后的渲染失败了，
        /// 像素是旧帧。
        pub(crate) rendered: u64,
        pub(crate) pixels: Vec<u8>,
    }

    pub(crate) fn now() -> Option<Instant> {
        NOW.with(Cell::get)
    }

    pub(crate) fn set_now(now: Instant) {
        NOW.with(|cell| cell.set(Some(now)));
    }

    pub(crate) fn dpi() -> Option<u32> {
        DPI.with(Cell::get)
    }

    pub(crate) fn offscreen() -> bool {
        OFFSCREEN.with(Cell::get)
    }

    /// 当前线程进入离屏模式并固定 DPI；时钟保持真实时间，直到调用 `set_now`。
    /// 必须在建窗之前创建，离开作用域时恢复全部接缝。
    pub(crate) struct OffscreenGuard(());

    impl OffscreenGuard {
        pub(crate) fn new(dpi: u32) -> Self {
            NOW.with(|cell| cell.set(None));
            DPI.with(|cell| cell.set(Some(dpi)));
            OFFSCREEN.with(|cell| cell.set(true));
            Self(())
        }
    }

    impl Drop for OffscreenGuard {
        fn drop(&mut self) {
            NOW.with(|cell| cell.set(None));
            DPI.with(|cell| cell.set(None));
            OFFSCREEN.with(|cell| cell.set(false));
        }
    }
}
