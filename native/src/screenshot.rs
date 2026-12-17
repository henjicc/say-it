//! --screenshot <文件.png> [simple|pro|phone] [页面] [dark]
//! 独立预览进程，只渲染空白工作区，不加载用户配置和历史。
use super::*;
use nsh_platform_windows::{AppOptions, AppView, Root};
use std::{
    error::Error,
    fs::File,
    io::BufWriter,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
        Gdi::*,
    },
    Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
    System::Ole::{OleInitialize, OleUninitialize},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

#[component]
fn Preview() -> impl IntoElement {
    if std::env::args_os().nth(3).is_some_and(|arg| arg == "phone") {
        return mobile::home(false);
    }
    let s = Studio::new(false);
    let mut args = std::env::args().skip(3);
    let pro = args.next().as_deref() == Some("pro");
    let page = match args.next().as_deref() {
        Some("captions") => Page::Captions,
        Some("assistant") => Page::Assistant,
        Some("transcript") => Page::Transcript,
        Some("settings") => Page::Settings,
        Some("lexicon") => Page::Lexicon,
        Some("history") => Page::History,
        Some("models") => Page::Models,
        _ => Page::Dictation,
    };
    s.go(page);
    let dark = args.next().as_deref() == Some("dark");
    s.prefs.update(|p| {
        p.pro = pro;
        p.theme = if dark { 2 } else { 1 }
    });
    workspace::workspace(s).into_element()
}

pub fn render_snapshot() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(2).ok_or("需要 PNG 输出路径")?;
    if std::env::args_os().nth(3).is_some_and(|v| v == "phone")
        && std::env::args_os().nth(4).is_some_and(|v| v != "dictation")
    {
        return Err("手机预览仅支持文本处理首页".into());
    }
    let size = match std::env::args().nth(3).as_deref() {
        Some("phone" | "narrow") => (390, 844),
        Some("pro" | "simple") | None => (1060, 720),
        Some("compact") => (720, 600),
        _ => return Err("无效的预览模式".into()),
    };
    // 本进程不进入正式入口，不能激活主窗口、注册托盘或接管单实例。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
    }
    let result = render(size);
    unsafe {
        OleUninitialize();
    }
    let (pixels, w, h) = result?;
    let mut out = png::Encoder::new(BufWriter::new(File::create_new(path)?), w, h);
    out.set_color(png::ColorType::Rgba);
    let mut writer = out.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}

fn render(size: (i32, i32)) -> Result<(Vec<u8>, u32, u32), Box<dyn Error>> {
    let id = "com.henjicc.sayit.nshbeta.preview";
    let app = AppView::new(
        None,
        AppOptions {
            app_id: id.into(),
            appearance: if std::env::args_os().nth(5).is_some_and(|v| v == "dark") {
                Appearance::Dark
            } else {
                Appearance::Light
            },
            skip_taskbar: true,
            size,
            ..Default::default()
        },
    )?;
    let hwnd = app.hwnd();
    // DWM 隐藏后才让 NSH 绘制。隐藏失败直接返回，避免窗口干扰用户。
    unsafe {
        let yes = 1i32;
        DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&yes as *const i32).cast(), 4)?;
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize,
        );
        SetWindowPos(
            hwnd,
            None,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - size.0 * 4,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        )?;
    }
    app.load(Root::new::<Preview>(|| ()).app_id(id).into());
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut previous = None;
    let result = loop {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() > deadline {
            break Err("预览窗口未产生稳定画面".into());
        }
        std::thread::sleep(Duration::from_millis(50));
        let frame = capture(hwnd)?;
        if frame.0.chunks_exact(4).any(|p| p != &frame.0[..4]) {
            if previous.as_ref() == Some(&frame) {
                break Ok(frame);
            }
            previous = Some(frame);
        }
    };
    app.stop();
    unsafe {
        DestroyWindow(hwnd)?;
    }
    result
}

fn capture(hwnd: HWND) -> Result<(Vec<u8>, u32, u32), Box<dyn Error>> {
    // HWND 由本进程的 AppView 创建。只请求该窗口的客户区，不读取桌面像素。
    unsafe {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area)?;
        let (w, h) = (area.right, area.bottom);
        if w <= 0 || h <= 0 {
            return Err("没有预览区域".into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bitmap.into());
        let printed = !old.is_invalid() && PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(3)).as_bool();
        let pixels = printed.then(|| {
            std::slice::from_raw_parts(bits as *const u8, w as usize * h as usize * 4).to_vec()
        });
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        let mut pixels = pixels.ok_or("无法读取预览画面")?;
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok((pixels, w as u32, h as u32))
    }
}
