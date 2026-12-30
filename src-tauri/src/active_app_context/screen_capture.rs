use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;
use std::time::Instant;

use image::{DynamicImage, RgbaImage};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetObjectW,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CAPTUREBLT, COLORONCOLOR, DIB_RGB_COLORS, HALFTONE, HBITMAP, HBRUSH, HDC, HGDIOBJ,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindowVisible, LoadCursorW, ShowWindow,
    CURSORINFO, CURSOR_SHOWING, DI_NORMAL, GWL_EXSTYLE, GW_HWNDPREV, HICON, ICONINFO, IDC_IBEAM,
    SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

use super::model::DEFAULT_MAX_CAPTURE_SIDE;

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
const MAX_ZORDER_WALK: usize = 64;
const OCCLUSION_MIN_OVERLAP_PX: i32 = 24;

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
}

pub(crate) struct CapturedWindowImage {
    pub(crate) image: DynamicImage,
    pub(crate) bounds: RECT,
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
    capture_window_with_policy(
        window_handle,
        occluding_window_handle,
        max_capture_side_override,
        false,
    )
}

/// 仅授权单窗口时强制离屏渲染，避免检查遮挡后切换窗口导致其他应用进入画面。
pub(crate) fn capture_window_with_policy(
    window_handle: isize,
    occluding_window_handle: Option<isize>,
    max_capture_side_override: Option<u32>,
    offscreen_only: bool,
) -> Result<CapturedWindowImage, String> {
    let started = Instant::now();
    let window = HWND(window_handle as *mut c_void);
    if window.0.is_null()
        || !unsafe { IsWindowVisible(window).as_bool() }
        || unsafe { IsIconic(window).as_bool() }
    {
        return Err("目标窗口不可见、已最小化或已经关闭".into());
    }
    if unsafe { IsHungAppWindow(window).as_bool() } {
        return Err("目标窗口无响应，已跳过截图".into());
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
    let quality = Quality::Ocr { include_layered };
    let offscreen = offscreen_only
        || is_occluded_by_other_window(window, bounds, occluding_window_handle);
    let mut pixels = if offscreen {
        // 目标窗口被其他可见顶层窗口遮挡时，绝不回退桌面 BitBlt，避免将上方其他窗口内容截入画面。
        let pw_pixels = capture_via_print_window(
            window,
            bounds,
            capture_width as i32,
            capture_height as i32,
            quality,
        )?;
        if pixels_look_uniform(&pw_pixels, capture_width, capture_height) {
            return Err("目标窗口被其他窗口遮挡且离屏渲染无有效画面".into());
        }
        pw_pixels
    } else {
        let bitblt_pixels = capture_screen_rect(
            bounds,
            width,
            height,
            capture_width as i32,
            capture_height as i32,
            quality,
        )?;
        if pixels_look_uniform(&bitblt_pixels, capture_width, capture_height) {
            match capture_via_print_window(
                window,
                bounds,
                capture_width as i32,
                capture_height as i32,
                quality,
            ) {
                Ok(pw_pixels) if !pixels_look_uniform(&pw_pixels, capture_width, capture_height) => {
                    pw_pixels
                }
                _ => bitblt_pixels,
            }
        } else {
            bitblt_pixels
        }
    };
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let image = RgbaImage::from_raw(capture_width, capture_height, pixels)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "无法构造窗口截图".to_string())?;

    Ok(CapturedWindowImage {
        image,
        bounds,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// 将当前系统鼠标光标合入已绘制高亮底的截图中（尖端/热点对齐 `(hx, hy)`）。
/// 返回 `true` 表示已完成绘制；若系统光标隐藏或 GDI 读取失败则返回 `false`，由调用方回退矢量光标。
pub(crate) fn composite_live_cursor(
    img: &mut RgbaImage,
    hx: f32,
    hy: f32,
    source_to_image_scale: f64,
) -> bool {
    let mut ci = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut ci) }.is_err()
        || (ci.flags.0 & CURSOR_SHOWING.0) == 0
        || ci.hCursor.is_invalid()
    {
        return false;
    }

    // Windows 默认文本工字光标是 1px 纯反色单色图标，在缩放后的静态截图里对比度弱；
    // 遇到标准 I-Beam 时直接绘制高对比度白边工字光标，既还原形态又清晰易辨。
    if unsafe { LoadCursorW(None, IDC_IBEAM) }
        .ok()
        .is_some_and(|ibeam| ibeam == ci.hCursor)
    {
        super::cursor_overlay::draw_ibeam_cursor(img, hx, hy);
        return true;
    }

    let mut icon_info = ICONINFO::default();
    if unsafe { GetIconInfo(HICON(ci.hCursor.0), &mut icon_info) }.is_err() {
        return false;
    }
    let _mask_guard = (!icon_info.hbmMask.is_invalid()).then_some(BitmapGuard(icon_info.hbmMask));
    let _color_guard =
        (!icon_info.hbmColor.is_invalid()).then_some(BitmapGuard(icon_info.hbmColor));

    let has_color = !icon_info.hbmColor.is_invalid();
    let measure_bitmap = if has_color {
        icon_info.hbmColor
    } else {
        icon_info.hbmMask
    };
    if measure_bitmap.is_invalid() {
        return false;
    }
    let mut bmp = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(measure_bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        )
    };
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
        return false;
    }
    let native_w = bmp.bmWidth;
    let native_h = if has_color {
        bmp.bmHeight.abs()
    } else {
        // 单色光标没有 hbmColor，hbmMask 垂直拼接了 AND 与 XOR 两张掩码，高度为光标实际高度的 2 倍。
        (bmp.bmHeight.abs() / 2).max(1)
    };

    let max_native = native_w.max(native_h) as f64;
    let draw_scale = if !has_color && max_native <= 48.0 {
        // 单色细线光标（如十字准星）保持 1:1，避免 GDI 最近邻缩放丢失 1px 笔画。
        1.0
    } else {
        // Windows 光标图标画布周围通常含约 40% 透明留白，34–48px 画布对应的可见指针约 20–28px，与高亮圆底比例协调。
        let natural = max_native * source_to_image_scale.clamp(0.25, 2.0);
        natural.clamp(34.0, 48.0) / max_native
    };
    let draw_w = (native_w as f64 * draw_scale).round().clamp(1.0, 64.0) as i32;
    let draw_h = (native_h as f64 * draw_scale).round().clamp(1.0, 64.0) as i32;
    let hot_x = (icon_info.xHotspot as f64 * draw_scale).round() as i32;
    let hot_y = (icon_info.yHotspot as f64 * draw_scale).round() as i32;
    let dst_x = hx.round() as i32 - hot_x;
    let dst_y = hy.round() as i32 - hot_y;

    let screen_dc = unsafe { GetDC(HWND::default()) };
    if screen_dc.is_invalid() {
        return false;
    }
    let _screen_dc_guard = ScreenDcGuard(screen_dc);

    let memory_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if memory_dc.is_invalid() {
        return false;
    }
    let _memory_dc_guard = MemoryDcGuard(memory_dc);

    let mut bitmap_info = BITMAPINFO::default();
    bitmap_info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: draw_w,
        biHeight: -draw_h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits = ptr::null_mut::<c_void>();
    let Ok(bitmap) = (unsafe {
        CreateDIBSection(
            screen_dc,
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            HANDLE::default(),
            0,
        )
    }) else {
        return false;
    };
    let _bitmap_guard = BitmapGuard(bitmap);
    if bits.is_null() {
        return false;
    }

    let old_object = unsafe { SelectObject(memory_dc, HGDIOBJ(bitmap.0)) };
    if old_object.is_invalid() {
        return false;
    }
    let _selected_guard = SelectedObjectGuard {
        dc: memory_dc,
        old: old_object,
    };

    let img_w = img.width() as i32;
    let img_h = img.height() as i32;
    let patch_bytes =
        unsafe { slice::from_raw_parts_mut(bits.cast::<u8>(), (draw_w * draw_h * 4) as usize) };
    for ly in 0..draw_h {
        let sy = dst_y + ly;
        for lx in 0..draw_w {
            let sx = dst_x + lx;
            let idx = ((ly * draw_w + lx) * 4) as usize;
            if sx >= 0 && sx < img_w && sy >= 0 && sy < img_h {
                let p = img.get_pixel(sx as u32, sy as u32).0;
                patch_bytes[idx] = p[2];
                patch_bytes[idx + 1] = p[1];
                patch_bytes[idx + 2] = p[0];
                patch_bytes[idx + 3] = 255;
            } else {
                patch_bytes[idx] = 0;
                patch_bytes[idx + 1] = 0;
                patch_bytes[idx + 2] = 0;
                patch_bytes[idx + 3] = 255;
            }
        }
    }

    if unsafe {
        DrawIconEx(
            memory_dc,
            0,
            0,
            HICON(ci.hCursor.0),
            draw_w,
            draw_h,
            0,
            HBRUSH::default(),
            DI_NORMAL,
        )
    }
    .is_err()
    {
        return false;
    }

    for ly in 0..draw_h {
        let sy = dst_y + ly;
        if sy < 0 || sy >= img_h {
            continue;
        }
        for lx in 0..draw_w {
            let sx = dst_x + lx;
            if sx < 0 || sx >= img_w {
                continue;
            }
            let idx = ((ly * draw_w + lx) * 4) as usize;
            let pixel = img.get_pixel_mut(sx as u32, sy as u32);
            pixel.0[0] = patch_bytes[idx + 2];
            pixel.0[1] = patch_bytes[idx + 1];
            pixel.0[2] = patch_bytes[idx];
            pixel.0[3] = 255;
        }
    }
    true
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

fn rects_significantly_overlap(a: RECT, b: RECT) -> bool {
    let overlap_w = a.right.min(b.right) - a.left.max(b.left);
    let overlap_h = a.bottom.min(b.bottom) - a.top.max(b.top);
    overlap_w >= OCCLUSION_MIN_OVERLAP_PX && overlap_h >= OCCLUSION_MIN_OVERLAP_PX
}

/// 沿 Z-order 向上检查目标窗口是否被其他可见顶层窗口显著遮挡（忽略本进程悬浮窗与点击穿透透明层）。
fn is_occluded_by_other_window(
    window: HWND,
    target_bounds: RECT,
    ignored_handle: Option<isize>,
) -> bool {
    let own_pid = std::process::id();
    let mut current = window;
    for _ in 0..MAX_ZORDER_WALK {
        let Ok(prev) = (unsafe { GetWindow(current, GW_HWNDPREV) }) else {
            break;
        };
        if prev.0.is_null() {
            break;
        }
        current = prev;
        if ignored_handle.is_some_and(|handle| prev.0 as isize == handle) {
            continue;
        }
        if !unsafe { IsWindowVisible(prev).as_bool() } || unsafe { IsIconic(prev).as_bool() } {
            continue;
        }
        // 忽略 DWM 隐藏窗口（挂起的 UWP 应用、其他虚拟桌面窗口等），避免误判遮挡。
        let mut cloaked = 0u32;
        if unsafe {
            DwmGetWindowAttribute(
                prev,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        }
        .is_ok()
            && cloaked != 0
        {
            continue;
        }
        let ex_style = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TRANSPARENT.0) != 0 {
            continue;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(prev, Some(&mut pid)) };
        if pid == own_pid && (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0 {
            continue;
        }
        if let Ok(other_bounds) = window_bounds(prev) {
            if rects_significantly_overlap(target_bounds, other_bounds) {
                return true;
            }
        }
    }
    false
}

/// 计算 `DWMWA_EXTENDED_FRAME_BOUNDS` 相对于 `GetWindowRect` 原点的可见裁剪区，
/// 避免 `PrintWindow` 包含左右/底部不可见 DWM 边框导致画面偏移与右侧/底部裁切。
fn print_window_crop_rect(window_rect: RECT, extended_bounds: RECT) -> (i32, i32, i32, i32) {
    let full_w = (window_rect.right - window_rect.left).max(1);
    let full_h = (window_rect.bottom - window_rect.top).max(1);
    let x = (extended_bounds.left - window_rect.left).clamp(0, full_w - 1);
    let y = (extended_bounds.top - window_rect.top).clamp(0, full_h - 1);
    let right = (extended_bounds.right - window_rect.left).clamp(x + 1, full_w);
    let bottom = (extended_bounds.bottom - window_rect.top).clamp(y + 1, full_h);
    (x, y, right - x, bottom - y)
}

/// 通过 `PrintWindow(PW_RENDERFULLCONTENT)` 离屏渲染目标窗口，避开上方置顶窗遮挡。
fn capture_via_print_window(
    window: HWND,
    extended_bounds: RECT,
    target_width: i32,
    target_height: i32,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    if unsafe { IsHungAppWindow(window).as_bool() } {
        return Err("目标窗口无响应，已跳过离屏截图".into());
    }
    let mut window_rect = RECT::default();
    unsafe { GetWindowRect(window, &mut window_rect) }
        .map_err(|error| format!("读取离屏截图窗口区域失败：{error}"))?;
    let full_width = window_rect.right - window_rect.left;
    let full_height = window_rect.bottom - window_rect.top;
    if full_width <= 0 || full_height <= 0 {
        return Err("离屏截图窗口尺寸无效".into());
    }
    let (crop_x, crop_y, crop_w, crop_h) = print_window_crop_rect(window_rect, extended_bounds);

    let screen_dc = unsafe { GetDC(HWND::default()) };
    if screen_dc.is_invalid() {
        return Err("获取屏幕设备上下文失败".into());
    }
    let _screen_dc_guard = ScreenDcGuard(screen_dc);

    let full_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if full_dc.is_invalid() {
        return Err("创建离屏窗口设备上下文失败".into());
    }
    let _full_dc_guard = MemoryDcGuard(full_dc);

    let mut full_info = BITMAPINFO::default();
    full_info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: full_width,
        biHeight: -full_height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut full_bits = ptr::null_mut::<c_void>();
    let full_bitmap = unsafe {
        CreateDIBSection(
            screen_dc,
            &full_info,
            DIB_RGB_COLORS,
            &mut full_bits,
            HANDLE::default(),
            0,
        )
    }
    .map_err(|error| format!("创建离屏截图位图失败：{error}"))?;
    let _full_bitmap_guard = BitmapGuard(full_bitmap);

    let old_full = unsafe { SelectObject(full_dc, HGDIOBJ(full_bitmap.0)) };
    if old_full.is_invalid() {
        return Err("将离屏位图选入设备上下文失败".into());
    }
    let _full_selected_guard = SelectedObjectGuard {
        dc: full_dc,
        old: old_full,
    };

    if !unsafe { PrintWindow(window, full_dc, PW_RENDERFULLCONTENT) }.as_bool() {
        return Err("PrintWindow 捕获目标窗口失败".into());
    }
    if full_bits.is_null() {
        return Err("离屏截图位图没有返回像素".into());
    }

    if crop_x == 0
        && crop_y == 0
        && crop_w == full_width
        && crop_h == full_height
        && full_width == target_width
        && full_height == target_height
    {
        let byte_len = target_width as usize * target_height as usize * 4;
        return Ok(unsafe { slice::from_raw_parts(full_bits.cast::<u8>(), byte_len) }.to_vec());
    }

    let scaled_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if scaled_dc.is_invalid() {
        return Err("创建缩放内存设备上下文失败".into());
    }
    let _scaled_dc_guard = MemoryDcGuard(scaled_dc);

    let mut scaled_info = BITMAPINFO::default();
    scaled_info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: target_width,
        biHeight: -target_height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut scaled_bits = ptr::null_mut::<c_void>();
    let scaled_bitmap = unsafe {
        CreateDIBSection(
            screen_dc,
            &scaled_info,
            DIB_RGB_COLORS,
            &mut scaled_bits,
            HANDLE::default(),
            0,
        )
    }
    .map_err(|error| format!("创建缩放截图位图失败：{error}"))?;
    let _scaled_bitmap_guard = BitmapGuard(scaled_bitmap);

    let old_scaled = unsafe { SelectObject(scaled_dc, HGDIOBJ(scaled_bitmap.0)) };
    if old_scaled.is_invalid() {
        return Err("将缩放位图选入设备上下文失败".into());
    }
    let _scaled_selected_guard = SelectedObjectGuard {
        dc: scaled_dc,
        old: old_scaled,
    };

    unsafe {
        if crop_w == target_width && crop_h == target_height {
            BitBlt(
                scaled_dc,
                0,
                0,
                target_width,
                target_height,
                full_dc,
                crop_x,
                crop_y,
                SRCCOPY,
            )
            .map_err(|error| format!("裁剪离屏截图失败：{error}"))?;
        } else {
            SetStretchBltMode(
                scaled_dc,
                if matches!(quality, Quality::Ocr { .. }) {
                    HALFTONE
                } else {
                    COLORONCOLOR
                },
            );
            StretchBlt(
                scaled_dc,
                0,
                0,
                target_width,
                target_height,
                full_dc,
                crop_x,
                crop_y,
                crop_w,
                crop_h,
                SRCCOPY,
            )
            .ok()
            .map_err(|error| format!("缩放离屏截图失败：{error}"))?;
        }
    }
    if scaled_bits.is_null() {
        return Err("缩放截图位图没有返回像素".into());
    }
    let byte_len = target_width as usize * target_height as usize * 4;
    Ok(unsafe { slice::from_raw_parts(scaled_bits.cast::<u8>(), byte_len) }.to_vec())
}

/// 采样 8×8 网格判断 BGRA 像素缓冲是否为纯单色空白/全黑异常帧。
fn pixels_look_uniform(bgra: &[u8], width: u32, height: u32) -> bool {
    let total = width as usize * height as usize * 4;
    if width == 0 || height == 0 || bgra.len() < total {
        return true;
    }
    let first = &bgra[0..3];
    let cols = 8.min(width as usize);
    let rows = 8.min(height as usize);
    for r in 0..rows {
        let y = (r * height as usize) / rows;
        for c in 0..cols {
            let x = (c * width as usize) / cols;
            let idx = (y * width as usize + x) * 4;
            if &bgra[idx..idx + 3] != first {
                return false;
            }
        }
    }
    true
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

    #[test]
    fn occlusion_overlap_ignores_thin_border_touch_and_catches_real_overlap() {
        use super::{rects_significantly_overlap, RECT};
        let target = RECT { left: 100, top: 100, right: 900, bottom: 700 };
        let thin_shadow = RECT { left: 890, top: 100, right: 950, bottom: 700 };
        let floating_note = RECT { left: 400, top: 200, right: 700, bottom: 500 };
        let disjoint = RECT { left: 1000, top: 100, right: 1400, bottom: 500 };
        assert!(!rects_significantly_overlap(target, thin_shadow));
        assert!(!rects_significantly_overlap(target, disjoint));
        assert!(rects_significantly_overlap(target, floating_note));
    }

    #[test]
    fn uniform_pixel_detector_flags_blank_frames_and_accepts_textured_frames() {
        use super::pixels_look_uniform;
        let blank_black = vec![0u8; 32 * 32 * 4];
        assert!(pixels_look_uniform(&blank_black, 32, 32));
        let mut with_content = blank_black.clone();
        let center_idx = (16 * 32 + 16) * 4;
        with_content[center_idx] = 240;
        with_content[center_idx + 1] = 240;
        with_content[center_idx + 2] = 240;
        assert!(!pixels_look_uniform(&with_content, 32, 32));
    }

    #[test]
    fn print_window_crop_trims_invisible_dwm_frame_borders() {
        use super::{print_window_crop_rect, RECT};
        let window_rect = RECT { left: 93, top: 100, right: 907, bottom: 707 };
        let extended = RECT { left: 100, top: 100, right: 900, bottom: 700 };
        assert_eq!(print_window_crop_rect(window_rect, extended), (7, 0, 800, 600));
    }
}
