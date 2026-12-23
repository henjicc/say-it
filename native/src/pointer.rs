//! 只由开发者页手动启动，报告随页面释放。截图只在本地识别线程内存中使用。
use super::*;
use crate::picker::{Picker, dropdown};
use ::windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use ::windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
use ::windows::core::Interface;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[path = "../../src-tauri/src/active_app_context/pointing.rs"]
mod dynamic;
#[path = "../../src-tauri/src/active_app_context/pointer_probe.rs"]
mod pointer_probe;
#[path = "../../src-tauri/src/active_app_context/uia_point.rs"]
mod uia_point;

mod windows {
    use super::*;
    use ::windows::Win32::UI::Accessibility::{
        UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_DataItemControlTypeId,
        UIA_HeaderItemControlTypeId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId,
        UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuControlTypeId,
        UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId, UIA_ScrollBarControlTypeId,
        UIA_SliderControlTypeId, UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId,
        UIA_TableControlTypeId, UIA_ToolBarControlTypeId, UIA_TreeControlTypeId,
        UIA_TreeItemControlTypeId, UIA_CONTROLTYPE_ID,
    };

    const NON_INPUT_CONTROL_TYPES: [UIA_CONTROLTYPE_ID; 19] = [
        UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_DataItemControlTypeId,
        UIA_HeaderItemControlTypeId,
        UIA_HyperlinkControlTypeId,
        UIA_ImageControlTypeId,
        UIA_ListControlTypeId,
        UIA_ListItemControlTypeId,
        UIA_MenuControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_RadioButtonControlTypeId,
        UIA_ScrollBarControlTypeId,
        UIA_SliderControlTypeId,
        UIA_SplitButtonControlTypeId,
        UIA_TabItemControlTypeId,
        UIA_TableControlTypeId,
        UIA_ToolBarControlTypeId,
        UIA_TreeControlTypeId,
        UIA_TreeItemControlTypeId,
    ];

    pub(super) fn is_non_input_control_type(control_type: UIA_CONTROLTYPE_ID) -> bool {
        NON_INPUT_CONTROL_TYPES.contains(&control_type)
    }

    pub(super) fn create_uia_automation(context: &str) -> Result<IUIAutomation, String> {
        let open = || unsafe {
            let client: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            client.SetTransactionTimeout(400)?;
            client.SetConnectionTimeout(400)?;
            client.cast()
        };
        open().map_err(|e| format!("无法初始化 {context}：{e}"))
    }
}

mod dynamic_monitor {
    use super::*;
    use ::windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowRect, IsHungAppWindow,
            WindowFromPoint,
        },
    };
    use pointer_probe::Reading;
    use std::time::Instant;

    fn image(
        hwnd: HWND,
        x: i32,
        y: i32,
        rect: [i32; 4],
    ) -> Result<(image::DynamicImage, (f32, f32)), String> {
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut bounds) }.map_err(|e| e.to_string())?;
        let (width, height) = dynamic::POINTER_REGION;
        let left = (x - width / 2).max(bounds.left).max(rect[0]);
        let top = (y - height / 2).max(bounds.top).max(rect[1]);
        let w = (x + width / 2).min(bounds.right).min(rect[2]) - left;
        let h = (y + height / 2).min(bounds.bottom).min(rect[3]) - top;
        if x < left || y < top || x >= left + w || y >= top + h {
            return Err("指向的控件已移动".into());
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
        let mut pixels = unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| e.to_string())?;
            let source = GetWindowDC(hwnd);
            let dest = CreateCompatibleDC(source);
            let old = SelectObject(dest, bitmap);
            let copy = (!source.is_invalid()
                && !old.is_invalid()
                && !bits.is_null()
                && BitBlt(
                    dest,
                    0,
                    0,
                    w,
                    h,
                    source,
                    left - bounds.left,
                    top - bounds.top,
                    SRCCOPY,
                )
                .is_ok()
                && GdiFlush().as_bool())
            .then(|| {
                std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4).to_vec()
            });
            if !old.is_invalid() {
                SelectObject(dest, old);
            }
            let _ = DeleteDC(dest);
            let _ = DeleteObject(bitmap);
            ReleaseDC(hwnd, source);
            copy.ok_or("无法截取控件区域")?
        };
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let rgba =
            image::RgbaImage::from_raw(w as u32, h as u32, pixels).ok_or("无法构建指向区域")?;
        Ok((
            image::DynamicImage::ImageRgba8(rgba),
            ((x - left) as f32 / w as f32, (y - top) as f32 / h as f32),
        ))
    }

    fn target(a: &IUIAutomation, x: i32, y: i32) -> Option<(HWND, [i32; 4])> {
        unsafe {
            let hwnd = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
            if hwnd.0.is_null()
                || hwnd != GetForegroundWindow()
                || IsHungAppWindow(hwnd).as_bool()
                || a.GetFocusedElement()
                    .ok()?
                    .CurrentIsPassword()
                    .ok()?
                    .as_bool()
            {
                return None;
            }
            let field = uia_point::element_at(a, x, y).ok()?;
            let rect = field.CurrentBoundingRectangle().ok()?;
            Some((hwnd, [rect.left, rect.top, rect.right, rect.bottom]))
        }
    }

    pub(super) fn probe_text(x: i32, y: i32, cancelled: &AtomicBool) -> Result<Reading, String> {
        let start = Instant::now();
        let a = uia_point::automation()?;
        let Some((hwnd, rect)) = target(&a, x, y) else {
            return Ok(Reading::default());
        };
        let found = match uia_point::pointed_by_uia(x, y) {
            uia_point::UiaPointResult::Found(text, source) => Some((text, source)),
            uia_point::UiaPointResult::FocusedInput => return Ok(Reading::default()),
            uia_point::UiaPointResult::Fallback(_) => None,
        };
        let uia_ms = start.elapsed().as_millis() as u64;
        let ocr = Instant::now();
        let valid = || target(&a, x, y) == Some((hwnd, rect)) && !cancelled.load(Ordering::Acquire);
        let recognize = || -> Result<Option<String>, String> {
            if !valid() {
                return Err("控件已切换".into());
            }
            let (image, at) = image(hwnd, x, y, rect)?;
            if !valid() {
                return Err("控件已切换".into());
            }
            let blocks = crate::ocr::recognize(&image)?;
            Ok(dynamic::pointed_block(
                &blocks,
                at,
                (image.width() as f32, image.height() as f32),
            ))
        };
        let (ocr_text, ocr_error) = match recognize() {
            Ok(text) => (text, None),
            Err(e) => (None, Some(e)),
        };
        let ocr_ms = ocr.elapsed().as_millis() as u64;
        let result_ms = if found.is_some() {
            uia_ms
        } else {
            uia_ms + ocr_ms
        };
        let found = found.or_else(|| {
            ocr_text
                .clone()
                .map(|text| (text, uia_point::PointSource::Ocr))
        });
        Ok(Reading {
            found,
            result_ms,
            ocr_text,
            ocr_error,
            ocr_ms,
        })
    }
}

pub const SECONDS: [u64; 3] = [10, 15, 30];

fn describe(element: Option<&uia_point::ElementInfo>) -> String {
    let Some(e) = element else {
        return "取不到".into();
    };
    let name = if e.name.trim().is_empty() {
        "（无名称）"
    } else {
        e.name.trim()
    };
    let kind = [e.control_type.as_str(), e.class_name.as_str(), "元素"]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap();
    let [left, top, right, bottom] = e.rect;
    format!("{kind}「{name}」 {}×{}", right - left, bottom - top)
}

fn report_view(data: &pointer_probe::ProbeReport) -> View {
    let t = theme();
    let reading = |name: &str, value: String| {
        row(
            name,
            view()
                .max_w(relative(0.72))
                .child(line(value.clone(), 13., t.fg).truncate())
                .tooltip(line(value, 12., t.fg)),
        )
    };
    let mut body = view().flex_col().child(line(
        format!(
            "采样 {} 次，认出指向 {} 次；取控件中位 {} ms，最慢 {} ms",
            data.samples.len(),
            data.pointings.len(),
            data.uia_p50_ms,
            data.uia_max_ms
        ),
        12.,
        t.muted,
    ));
    for (i, p) in data.pointings.iter().enumerate() {
        let source = match p.source {
            Some(uia_point::PointSource::Text) => "按坐标取行",
            Some(uia_point::PointSource::Control) => "控件名称",
            Some(uia_point::PointSource::Ocr) => "截图识别",
            None => "",
        };
        let actual = p.result.as_ref().map_or_else(
            || format!("没取到（{} ms）", p.result_ms),
            |v| format!("{v}（{source}，{} ms）", p.result_ms),
        );
        body = body
            .child(group(&format!(
                "第 {} 次 · {:.1} 秒",
                i + 1,
                p.t_ms as f32 / 1000.
            )))
            .child(reading("实际取到", actual))
            .child(reading(
                "只用截图识别（控件内）",
                format!(
                    "{}（{} ms）",
                    p.ocr_error
                        .as_deref()
                        .or(p.ocr_text.as_deref())
                        .unwrap_or("没取到"),
                    p.ocr_ms
                ),
            ))
            .child(reading(
                "光标所在的整行",
                p.line.as_ref().map_or_else(
                    || format!("取不到：{}", p.line_error.as_deref().unwrap_or_default()),
                    |l| format!("第 {} 个字 ｜ {}", l.offset + 1, l.line),
                ),
            ))
            .child(reading("光标下的控件", describe(p.element.as_ref())))
            .child(reading(
                "晃动覆盖的区域",
                p.region.as_ref().map_or_else(
                    || "取不到".into(),
                    |r| {
                        format!(
                            "{}（覆盖 {:.0}%）",
                            describe(Some(&r.element)),
                            r.coverage * 100.
                        )
                    },
                ),
            ));
    }
    body
}

static PROBE_LAST_REPORT: std::sync::Mutex<Option<pointer_probe::ProbeReport>> =
    std::sync::Mutex::new(None);
static PROBE_SAVED_PATH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static PROBE_RUNNING: AtomicBool = AtomicBool::new(false);
static PROBE_CANCEL: std::sync::Mutex<Option<Arc<AtomicBool>>> = std::sync::Mutex::new(None);
static PROBE_STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn save_probe_report(data: &pointer_probe::ProbeReport) -> Option<String> {
    let dir = crate::settings_ext::effective_data_dir()?.join("dev-traces");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("pointer-probe-{stamp}.json"));
    let json = serde_json::to_string_pretty(data).ok()?;
    std::fs::write(&path, json).ok()?;
    Some(path.display().to_string())
}

pub fn page(s: Studio) -> View {
    let duration = signal(1usize);
    let active = signal(PROBE_RUNNING.load(Ordering::Acquire));
    let status = signal(
        PROBE_STATUS
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default(),
    );
    let saved_path = signal(
        PROBE_SAVED_PATH
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default(),
    );
    let rev = signal(0u64);
    let report = stored(
        if s.preview && std::env::args().nth(11).as_deref() == Some("pointing") {
            let element = uia_point::ElementInfo {
                control_type: "按钮".into(),
                name: "导出设置".into(),
                class_name: String::new(),
                rect: [0, 0, 120, 36],
            };
            let sample = pointer_probe::Sample {
                t_ms: 1200,
                x: 60,
                y: 18,
                uia_ms: 3,
                chain: vec![element.clone()],
                error: None,
            };
            Some(pointer_probe::ProbeReport {
                samples: vec![sample],
                uia_p50_ms: 3,
                uia_max_ms: 3,
                pointings: vec![pointer_probe::Pointing {
                    t_ms: 1200,
                    x: 60,
                    y: 18,
                    result: Some(element.name.clone()),
                    source: Some(uia_point::PointSource::Control),
                    result_ms: 3,
                    ocr_text: Some(element.name.clone()),
                    ocr_ms: 42,
                    ocr_error: None,
                    line: None,
                    line_error: Some("控件没有文字范围".into()),
                    element: Some(element.clone()),
                    region: Some(pointer_probe::Region {
                        element,
                        coverage: 1.,
                    }),
                    trail_rect: None,
                    samples_used: 1,
                }],
            })
        } else {
            PROBE_LAST_REPORT.lock().ok().and_then(|g| g.clone())
        },
    );
    if !s.preview {
        effect(move || {
            let _ = rev.get();
            if !PROBE_RUNNING.load(Ordering::Acquire) {
                return;
            }
            spawn(async move {
                timer(Duration::from_millis(300)).await;
                let running = PROBE_RUNNING.load(Ordering::Acquire);
                let _ = active.try_set(running);
                if let Ok(st) = PROBE_STATUS.lock() {
                    let _ = status.try_set(st.clone());
                }
                if !running {
                    if let Ok(guard) = PROBE_LAST_REPORT.lock()
                        && guard.is_some()
                    {
                        report.replace(guard.clone());
                    }
                    if let Ok(path) = PROBE_SAVED_PATH.lock() {
                        let _ = saved_path.try_set(path.clone().unwrap_or_default());
                    }
                }
                if let Some(n) = rev.try_get() {
                    let _ = rev.try_set(n.wrapping_add(1));
                }
            });
        });
    }
    let start = move || {
        if s.preview || active.get_untracked() || s.exiting.get() {
            return;
        }
        let seconds = SECONDS[duration.get_untracked()];
        let token = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = PROBE_CANCEL.lock() {
            *g = Some(token.clone());
        }
        PROBE_RUNNING.store(true, Ordering::Release);
        if let Ok(mut g) = PROBE_LAST_REPORT.lock() {
            *g = None;
        }
        if let Ok(mut g) = PROBE_SAVED_PATH.lock() {
            *g = None;
        }
        report.replace(None);
        saved_path.set(String::new());
        active.set(true);
        let init_msg = "3 秒后开始，请切到要测试的软件".to_owned();
        if let Ok(mut g) = PROBE_STATUS.lock() {
            *g = init_msg.clone();
        }
        status.set(init_msg);
        rev.update(|n| *n = n.wrapping_add(1));
        std::thread::Builder::new()
            .name("pointer-probe".into())
            .spawn(move || {
                for _ in 0..30 {
                    if token.load(Ordering::Acquire) {
                        PROBE_RUNNING.store(false, Ordering::Release);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                if let Ok(mut g) = PROBE_STATUS.lock() {
                    *g = "正在记录，晃动或停住鼠标指着要测的地方".into();
                }
                let result = pointer_probe::run(Duration::from_secs(seconds), &token);
                PROBE_RUNNING.store(false, Ordering::Release);
                if token.load(Ordering::Acquire) {
                    if let Ok(mut g) = PROBE_STATUS.lock() {
                        g.clear();
                    }
                    return;
                }
                match result {
                    Ok(data) => {
                        let path = save_probe_report(&data);
                        if let Ok(mut g) = PROBE_SAVED_PATH.lock() {
                            *g = path;
                        }
                        if let Ok(mut g) = PROBE_LAST_REPORT.lock() {
                            *g = Some(data);
                        }
                        if let Ok(mut g) = PROBE_STATUS.lock() {
                            g.clear();
                        }
                    }
                    Err(e) => {
                        if let Ok(mut g) = PROBE_STATUS.lock() {
                            *g = format!("失败：{e}");
                        }
                    }
                }
            })
            .ok();
    };
    let stop = move || {
        if let Ok(g) = PROBE_CANCEL.lock()
            && let Some(tok) = g.as_ref()
        {
            tok.store(true, Ordering::Release);
        }
        PROBE_RUNNING.store(false, Ordering::Release);
        if let Ok(mut g) = PROBE_STATUS.lock() {
            g.clear();
        }
        active.set(false);
        status.set(String::new());
    };
    let t = theme();
    view()
        .flex_col()
        .child(dropdown(s, Picker::Probe(duration, active)))
        .child(
            row(
                "指向测试",
                dynamic(move || {
                    if active.get() {
                        button("停止", false, stop)
                    } else {
                        button("开始", true, start)
                    }
                }),
            )
            .tooltip(line(
                "开始后有 3 秒切换软件。测试期间读取鼠标指向的控件，并在本机识别控件附近的文字。切换页面也会在后台继续采集，结束后写入 dev-traces。",
                12.,
                t.fg,
            )),
        )
        .child(dynamic(move || {
            let _ = rev.get();
            let text_val = status.get();
            if !text_val.is_empty() {
                return view().child(line(
                    text_val,
                    12.,
                    if active.get() { t.muted } else { t.err },
                ));
            }
            let path_val = saved_path.get();
            report.with(|v| {
                v.as_ref().map_or_else(view, |data| {
                    report_view(data).when(!path_val.is_empty(), |w| {
                        w.child(
                            view()
                                .mt(px(12.))
                                .pt(px(8.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .gap(px(4.))
                                .child(line("完整 JSON 探针日志已保存：", 11.5, t.subtle))
                                .child(
                                    text(path_val.clone())
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.5))
                                        .text_color(rgb(t.muted)),
                                ),
                        )
                    })
                })
            })
        }))
}

pub(crate) fn api_current() -> serde_json::Value {
    let running = PROBE_RUNNING.load(Ordering::Acquire);
    let status = PROBE_STATUS
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let saved_path = PROBE_SAVED_PATH
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let report = PROBE_LAST_REPORT
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .and_then(|r| serde_json::to_value(r).ok());
    serde_json::json!({
        "running": running,
        "status": status,
        "savedPath": saved_path,
        "report": report,
    })
}

pub(crate) fn api_start(seconds: u64) -> Result<serde_json::Value, String> {
    let seconds = seconds.clamp(1, 60);
    if PROBE_RUNNING.swap(true, Ordering::AcqRel) {
        return Err("指向测试正在运行".into());
    }
    let token = Arc::new(AtomicBool::new(false));
    if let Ok(mut g) = PROBE_CANCEL.lock() {
        *g = Some(token.clone());
    }
    if let Ok(mut g) = PROBE_LAST_REPORT.lock() {
        *g = None;
    }
    if let Ok(mut g) = PROBE_SAVED_PATH.lock() {
        *g = None;
    }
    if let Ok(mut g) = PROBE_STATUS.lock() {
        *g = "3 秒后开始，请切到要测试的软件".into();
    }
    if let Err(err) = std::thread::Builder::new()
        .name("pointer-probe-api".into())
        .spawn(move || {
            for _ in 0..30 {
                if token.load(Ordering::Acquire) {
                    PROBE_RUNNING.store(false, Ordering::Release);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if let Ok(mut g) = PROBE_STATUS.lock() {
                *g = "正在记录，晃动或停住鼠标指着要测的地方".into();
            }
            let result = pointer_probe::run(Duration::from_secs(seconds), &token);
            PROBE_RUNNING.store(false, Ordering::Release);
            if token.load(Ordering::Acquire) {
                if let Ok(mut g) = PROBE_STATUS.lock() {
                    g.clear();
                }
                return;
            }
            match result {
                Ok(data) => {
                    let path = save_probe_report(&data);
                    if let Ok(mut g) = PROBE_SAVED_PATH.lock() {
                        *g = path;
                    }
                    if let Ok(mut g) = PROBE_LAST_REPORT.lock() {
                        *g = Some(data);
                    }
                    if let Ok(mut g) = PROBE_STATUS.lock() {
                        g.clear();
                    }
                }
                Err(e) => {
                    if let Ok(mut g) = PROBE_STATUS.lock() {
                        *g = format!("失败：{e}");
                    }
                }
            }
        })
    {
        PROBE_RUNNING.store(false, Ordering::Release);
        return Err(format!("无法启动指向测试线程：{err}"));
    }
    Ok(serde_json::json!({
        "status": "started",
        "seconds": seconds,
    }))
}

pub(crate) fn probe_cursor_text_for_foreground(fg_hwnd: isize) -> Option<(String, bool)> {
    use ::windows::Win32::Foundation::{HWND, POINT};
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetCursorPos, IsHungAppWindow, WindowFromPoint,
    };
    if fg_hwnd == 0 {
        return None;
    }
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    let under = unsafe { WindowFromPoint(pt) };
    if under.is_invalid() {
        return None;
    }
    let root = unsafe { GetAncestor(under, GA_ROOT) };
    let target_root = HWND(fg_hwnd as *mut std::ffi::c_void);
    if root != target_root || unsafe { IsHungAppWindow(root) }.as_bool() {
        return None;
    }
    // 密码框或检查失败时按 fail-closed 拦截，防止非黑名单应用中的登录页发生 UIA/局部 OCR 泄露。
    if crate::delivery::focused_target_is_password(fg_hwnd).unwrap_or(true) {
        return None;
    }
    match uia_point::pointed_by_uia(pt.x, pt.y) {
        uia_point::UiaPointResult::Found(text, _) => {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some((trimmed.chars().take(200).collect(), true));
            }
            None
        }
        // 仅在非密码框/非焦点输入框的普通无文本区域（如 Canvas/PDF）做局部截图 OCR 兜底。
        uia_point::UiaPointResult::Fallback(Some(_)) => {
            crate::context::pointer_crop_ocr_windows(fg_hwnd, pt.x, pt.y)
                .map(|text| (text.chars().take(200).collect(), false))
        }
        uia_point::UiaPointResult::FocusedInput | uia_point::UiaPointResult::Fallback(None) => None,
    }
}
