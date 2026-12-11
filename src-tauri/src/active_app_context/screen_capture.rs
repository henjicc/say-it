use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;
use std::time::Instant;

use image::{DynamicImage, RgbaImage};
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    COLORONCOLOR, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, ShowWindow, GWL_EXSTYLE, SW_HIDE,
    SW_SHOWNOACTIVATE, WS_EX_LAYERED,
};

use super::model::DEFAULT_MAX_CAPTURE_SIDE;

pub(crate) struct CapturedWindowImage {
    pub(crate) image: DynamicImage,
    pub(crate) elapsed_ms: u64,
}

struct HiddenWindowGuard {
    window: HWND,
    hidden: bool,
}

impl HiddenWindowGuard {
    fn new(window_handle: Option<isize>) -> Self {
        let window = HWND(window_handle.unwrap_or_default() as *mut c_void);
        let hidden = !window.0.is_null() && unsafe { IsWindowVisible(window).as_bool() };
        if hidden {
            unsafe {
                let _ = ShowWindow(window, SW_HIDE);
                let _ = DwmFlush();
            }
        }
        Self { window, hidden }
    }
}

impl Drop for HiddenWindowGuard {
    fn drop(&mut self) {
        if self.hidden {
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                let _ = DwmFlush();
            }
        }
    }
}

pub(crate) fn capture_window(
    window_handle: isize,
    occluding_window_handle: Option<isize>,
    max_capture_side_override: Option<u32>,
) -> Result<CapturedWindowImage, String> {
    let started = Instant::now();
    let window = HWND(window_handle as *mut c_void);
    if window.0.is_null()
        || !unsafe { IsWindowVisible(window).as_bool() }
        || unsafe { IsIconic(window).as_bool() }
    {
        return Err("目标窗口不可见、已最小化或已经关闭".into());
    }

    // 调试窗口置顶时会遮住目标应用。只在同步拷贝屏幕像素期间隐藏它，
    // DwmFlush 确保合成器已经提交显隐状态，避免调试界面进入截图。
    let _hidden_window = HiddenWindowGuard::new(occluding_window_handle);
    let bounds = window_bounds(window)?;
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if width <= 0 || height <= 0 {
        return Err("目标窗口截图尺寸无效".into());
    }

    let max_capture_side = max_capture_side_override.unwrap_or(DEFAULT_MAX_CAPTURE_SIDE);
    let (capture_width, capture_height) =
        scaled_dimensions(width as u32, height as u32, max_capture_side);
    // 只有目标窗口本身是 WS_EX_LAYERED 分层窗口时才带 CAPTUREBLT：
    // 普通窗口（DWM 合成的浏览器/编辑器/聊天/Office 等）纯 SRCCOPY 即可完整截取，
    // 去掉多余的 CAPTUREBLT 既能避免开始听写瞬间硬件鼠标指针闪烁，也能避免把分层悬浮球截入画面。
    let include_layered =
        (unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32 & WS_EX_LAYERED.0) != 0;
    let mut pixels = capture_screen_rect(
        bounds,
        width,
        height,
        capture_width as i32,
        capture_height as i32,
        Quality::Ocr { include_layered },
    )?;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let image = RgbaImage::from_raw(capture_width, capture_height, pixels)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "无法构造窗口截图".to_string())?;

    Ok(CapturedWindowImage {
        image,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// 窗口的灰度缩略图，长边这么多像素，只用来判断窗口内容有没有明显变化。
const THUMBNAIL_SIDE: u32 = 48;

#[derive(Clone, Copy, PartialEq)]
enum Quality {
    /// 截给 OCR：平滑缩放；仅目标窗口自身为分层窗口时才带 CAPTUREBLT，避免触发鼠标指针闪烁。
    Ocr { include_layered: bool },
    /// 缩略图和局部截取：最近邻缩放；不带 CAPTUREBLT，它在部分系统上会让鼠标指针闪一下，
    /// 每隔几百毫秒截一次时很明显。
    Quick,
}

fn capture_rop(quality: Quality) -> windows::Win32::Graphics::Gdi::ROP_CODE {
    match quality {
        Quality::Ocr {
            include_layered: true,
        } => SRCCOPY | CAPTUREBLT,
        Quality::Ocr {
            include_layered: false,
        }
        | Quality::Quick => SRCCOPY,
    }
}

pub(crate) fn window_thumbnail(window_handle: isize) -> Result<Vec<u8>, String> {
    let window = HWND(window_handle as *mut c_void);
    if window.0.is_null() || unsafe { IsIconic(window).as_bool() } {
        return Err("目标窗口已最小化或已经关闭".into());
    }
    let bounds = window_bounds(window)?;
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if width <= 0 || height <= 0 {
        return Err("目标窗口截图尺寸无效".into());
    }
    let (target_width, target_height) = scaled_dimensions(width as u32, height as u32, THUMBNAIL_SIDE);
    let pixels = capture_screen_rect(bounds, width, height, target_width as i32, target_height as i32, Quality::Quick)?;
    // 只比较明暗：BGRA 里取绿色通道就够了。
    Ok(pixels.chunks_exact(4).map(|pixel| pixel[1]).collect())
}

/// 按原始像素截取屏幕上的一块区域（屏幕坐标），只截落在这个窗口里的部分；返回截图和实际截取的区域。
pub(crate) fn capture_window_region(window_handle: isize, region: RECT) -> Result<(DynamicImage, RECT), String> {
    let window = window_bounds(HWND(window_handle as *mut c_void))?;
    let bounds = RECT {
        left: region.left.max(window.left),
        top: region.top.max(window.top),
        right: region.right.min(window.right),
        bottom: region.bottom.min(window.bottom),
    };
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if width <= 0 || height <= 0 {
        return Err("截取区域尺寸无效".into());
    }
    let mut pixels = capture_screen_rect(bounds, width, height, width, height, Quality::Quick)?;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let image = RgbaImage::from_raw(width as u32, height as u32, pixels)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "无法构造区域截图".to_string())?;
    Ok((image, bounds))
}

fn scaled_dimensions(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let longest_side = width.max(height);
    if longest_side <= max_side {
        return (width, height);
    }
    let scale = max_side as f64 / longest_side as f64;
    (
        (width as f64 * scale).round().max(1.0) as u32,
        (height as f64 * scale).round().max(1.0) as u32,
    )
}

fn window_bounds(window: HWND) -> Result<RECT, String> {
    let mut bounds = RECT::default();
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    };
    if dwm_result.is_err() || bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        unsafe { GetWindowRect(window, &mut bounds) }
            .map_err(|error| format!("读取目标窗口区域失败：{error}"))?;
    }
    Ok(bounds)
}

struct ScreenDcGuard(HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(HWND::default(), self.0);
        }
    }
}

struct MemoryDcGuard(HDC);
impl Drop for MemoryDcGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct BitmapGuard(HBITMAP);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

struct SelectedObjectGuard {
    dc: HDC,
    old: HGDIOBJ,
}
impl Drop for SelectedObjectGuard {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
        }
    }
}

fn capture_screen_rect(
    bounds: RECT,
    source_width: i32,
    source_height: i32,
    target_width: i32,
    target_height: i32,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    let rop = capture_rop(quality);
    let screen_dc = unsafe { GetDC(HWND::default()) };
    if screen_dc.is_invalid() {
        return Err("获取屏幕设备上下文失败".into());
    }
    let _screen_dc_guard = ScreenDcGuard(screen_dc);

    let memory_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if memory_dc.is_invalid() {
        return Err("创建截图内存设备上下文失败".into());
    }
    let _memory_dc_guard = MemoryDcGuard(memory_dc);

    let mut bitmap_info = BITMAPINFO::default();
    bitmap_info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: target_width,
        // 负高度创建自上而下的 DIB，省去整张图的垂直翻转。
        biHeight: -target_height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits = ptr::null_mut::<c_void>();
    let bitmap = unsafe {
        CreateDIBSection(
            screen_dc,
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            HANDLE::default(),
            0,
        )
    }
    .map_err(|error| format!("创建截图位图失败：{error}"))?;
    let _bitmap_guard = BitmapGuard(bitmap);

    let old_object = unsafe { SelectObject(memory_dc, HGDIOBJ(bitmap.0)) };
    if old_object.is_invalid() {
        return Err("将截图位图选入内存设备上下文失败".into());
    }
    let _selected_guard = SelectedObjectGuard {
        dc: memory_dc,
        old: old_object,
    };

    let capture_result = unsafe {
        if source_width == target_width && source_height == target_height {
            BitBlt(
                memory_dc,
                0,
                0,
                target_width,
                target_height,
                screen_dc,
                bounds.left,
                bounds.top,
                rop,
            )
        } else {
            SetStretchBltMode(
                memory_dc,
                if matches!(quality, Quality::Ocr { .. }) {
                    HALFTONE
                } else {
                    COLORONCOLOR
                },
            );
            StretchBlt(
                memory_dc,
                0,
                0,
                target_width,
                target_height,
                screen_dc,
                bounds.left,
                bounds.top,
                source_width,
                source_height,
                rop,
            )
            .ok()
        }
    };
    capture_result.map_err(|error| format!("拷贝目标窗口屏幕像素失败：{error}"))?;
    if bits.is_null() {
        return Err("截图位图没有返回像素".to_string());
    }
    let byte_len = target_width as usize * target_height as usize * 4;
    Ok(unsafe { slice::from_raw_parts(bits.cast::<u8>(), byte_len) }.to_vec())
}

#[cfg(test)]
mod tests {
    use super::{
        capture_rop, scaled_dimensions, Quality, CAPTUREBLT,
        DEFAULT_MAX_CAPTURE_SIDE as MAX_CAPTURE_SIDE, SRCCOPY,
    };

    #[test]
    fn ocr_capture_only_uses_captureblt_for_layered_target_windows() {
        assert_eq!(
            capture_rop(Quality::Ocr {
                include_layered: false
            }),
            SRCCOPY
        );
        assert_eq!(
            capture_rop(Quality::Ocr {
                include_layered: true
            }),
            SRCCOPY | CAPTUREBLT
        );
        assert_eq!(capture_rop(Quality::Quick), SRCCOPY);
    }

    #[test]
    fn top_down_bgra_pixels_convert_to_opaque_rgba() {
        let mut pixels = vec![3, 2, 1, 0, 30, 20, 10, 128];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        assert_eq!(pixels, vec![1, 2, 3, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn capture_dimensions_bound_large_windows_without_changing_aspect_ratio() {
        assert_eq!(
            scaled_dimensions(1_280, 720, MAX_CAPTURE_SIDE),
            (1_280, 720)
        );
        assert_eq!(
            scaled_dimensions(1_920, 1_080, MAX_CAPTURE_SIDE),
            (1_600, 900)
        );
        assert_eq!(
            scaled_dimensions(3_862, 2_122, MAX_CAPTURE_SIDE),
            (1_600, 879)
        );
        assert_eq!(
            scaled_dimensions(2_160, 3_840, MAX_CAPTURE_SIDE),
            (900, 1_600)
        );
    }

    #[test]
    fn scaled_dimensions_honors_a_custom_cap() {
        assert_eq!(scaled_dimensions(3_840, 2_160, 3_200), (3_200, 1_800));
        assert_eq!(scaled_dimensions(1_280, 720, 3_200), (1_280, 720));
    }
}
