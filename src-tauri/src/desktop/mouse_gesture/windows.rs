use super::*;
use std::cell::RefCell;
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorInfo, GetCursorPos,
    GetMessageW, LoadCursorW, PostThreadMessageW, RegisterClassW, TranslateMessage, CURSORINFO,
    CURSOR_SHOWING, CW_USEDEFAULT, HWND_MESSAGE, IDC_IBEAM, MSG, RI_MOUSE_BUTTON_4_DOWN,
    RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP,
    RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_DOWN, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_INPUT, WM_QUIT, WNDCLASSW,
};

type Callback = fn(f64, f64, bool, bool, bool, u8, bool);

fn cursor_is_ibeam() -> bool {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return false;
    }
    if (info.flags.0 & CURSOR_SHOWING.0) == 0 || info.hCursor.0.is_null() {
        return false;
    }
    unsafe { LoadCursorW(None, IDC_IBEAM) }.is_ok_and(|ibeam| info.hCursor == ibeam)
}
static CALLBACK: OnceLock<Callback> = OnceLock::new();
static THREAD_ID: Mutex<Option<u32>> = Mutex::new(None);
thread_local! {
    // 每次监听线程重建都有独立状态，旧线程退出不能污染新线程的按钮状态。
    static BUTTONS: RefCell<RawMouseButtons> = RefCell::new(RawMouseButtons::default());
}

const BUTTON_DOWN_FLAGS: u32 = RI_MOUSE_LEFT_BUTTON_DOWN
    | RI_MOUSE_RIGHT_BUTTON_DOWN
    | RI_MOUSE_MIDDLE_BUTTON_DOWN
    | RI_MOUSE_BUTTON_4_DOWN
    | RI_MOUSE_BUTTON_5_DOWN;

#[derive(Default)]
struct RawMouseButtons {
    down_flags: u32,
}

impl RawMouseButtons {
    fn needs_sample(&self, flags: u32, shake: bool) -> bool {
        // 拖动时保留移动包，避免鼠标返回按下位置时被误计为单击。
        shake || flags != 0 || self.down_flags & RI_MOUSE_LEFT_BUTTON_DOWN != 0
    }

    fn push(&mut self, flags: u32, mut emit: impl FnMut(bool, bool, bool)) {
        // 同一包若同时携带按下和释放，也要形成完整点击，不能把两个沿合成一个样本。
        let packets =
            if flags & RI_MOUSE_LEFT_BUTTON_DOWN != 0 && flags & RI_MOUSE_LEFT_BUTTON_UP != 0 {
                [
                    Some(flags & !RI_MOUSE_LEFT_BUTTON_UP),
                    Some(RI_MOUSE_LEFT_BUTTON_UP),
                ]
            } else {
                [Some(flags), None]
            };
        for flags in packets.into_iter().flatten() {
            self.down_flags |= flags & BUTTON_DOWN_FLAGS;
            // RAWMOUSE 每个按钮的 UP 标记紧邻其 DOWN 标记，高一位。
            self.down_flags &= !((flags >> 1) & BUTTON_DOWN_FLAGS);
            emit(
                self.down_flags != 0,
                flags & RI_MOUSE_LEFT_BUTTON_DOWN != 0,
                flags & RI_MOUSE_LEFT_BUTTON_UP != 0,
            );
        }
    }
}

fn mouse_button_flags(raw: &RAWINPUT, copied: u32) -> Result<Option<u32>, String> {
    if copied < std::mem::size_of::<RAWINPUTHEADER>() as u32 {
        return Err("Windows 原始鼠标输入头不完整".into());
    }
    if raw.header.dwType != RIM_TYPEMOUSE.0 {
        return Ok(None);
    }
    if copied < std::mem::size_of::<RAWINPUT>() as u32 {
        return Err("Windows 原始鼠标输入数据不完整".into());
    }
    // 已验证设备类型及结构长度，才能读取对应的 union 分支。
    Ok(Some(
        unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags } as u32,
    ))
}

fn read_mouse_button_flags(lparam: LPARAM) -> Result<Option<u32>, String> {
    // 本窗口只注册鼠标；使用对齐的固定结构，不在高频输入回调里分配字节缓冲区。
    let mut raw = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let copied = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut _),
            RID_INPUT,
            Some((&mut raw as *mut RAWINPUT).cast()),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if copied == u32::MAX {
        return Err(format!(
            "读取 Windows 原始鼠标输入失败：{}",
            windows::core::Error::from_win32()
        ));
    }
    mouse_button_flags(&raw, copied)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_INPUT {
        // WM_INPUT 是队列中的事件；GetAsyncKeyState 是处理时的最新状态，
        // 无法还原排队期间的按下/释放。连击边沿必须以当前原始输入包为准。
        match read_mouse_button_flags(lparam) {
            Ok(Some(flags)) => {
                if !BUTTONS.with(|v| {
                    v.borrow()
                        .needs_sample(flags, SHAKE_ENABLED.load(Ordering::Relaxed))
                }) {
                    return unsafe { DefWindowProcW(window, message, wparam, lparam) };
                }
                let mut point = POINT::default();
                let position = unsafe { GetCursorPos(&mut point) };
                BUTTONS.with(|buttons| {
                    buttons.borrow_mut().push(flags, |down, pressed, released| {
                        if position.is_ok() {
                            if let Some(callback) = CALLBACK.get() {
                                let ibeam = (pressed || released) && cursor_is_ibeam();
                                callback(
                                    point.x as f64,
                                    point.y as f64,
                                    down,
                                    pressed,
                                    released,
                                    0,
                                    ibeam,
                                );
                            }
                        }
                    });
                });
                if let Err(error) = position {
                    eprintln!("[mouse-gesture] 读取鼠标位置失败：{error}");
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("[mouse-gesture] {error}"),
        }
    }
    // 前台原始输入仍需 DefWindowProc 完成系统清理。
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

pub(super) fn start(callback: Callback) -> Result<(), String> {
    let _ = CALLBACK.set(callback);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || unsafe {
        let instance = match GetModuleHandleW(None) {
            Ok(value) => value,
            Err(error) => {
                let _ = ready_tx.send(Err(format!("读取 Windows 模块失败：{error}")));
                return;
            }
        };
        let class_name = w!("SayItMouseGestureInput");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            HWND_MESSAGE,
            None,
            instance,
            None,
        ) {
            Ok(value) => value,
            Err(error) => {
                let _ = ready_tx.send(Err(format!("创建 Windows 鼠标监听窗口失败：{error}")));
                return;
            }
        };
        let device = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window,
        };
        if let Err(error) =
            RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32)
        {
            let _ = DestroyWindow(window);
            let _ = ready_tx.send(Err(format!("注册 Windows 原始鼠标输入失败：{error}")));
            return;
        }
        // 全局状态只用于启动时初始化已按住的按钮，不参与后续点击边沿推断。
        BUTTONS.with(|buttons| {
            let mut buttons = buttons.borrow_mut();
            for (key, flag) in [
                (VK_LBUTTON, RI_MOUSE_LEFT_BUTTON_DOWN),
                (VK_RBUTTON, RI_MOUSE_RIGHT_BUTTON_DOWN),
                (VK_MBUTTON, RI_MOUSE_MIDDLE_BUTTON_DOWN),
                (VK_XBUTTON1, RI_MOUSE_BUTTON_4_DOWN),
                (VK_XBUTTON2, RI_MOUSE_BUTTON_5_DOWN),
            ] {
                if (GetAsyncKeyState(key.0 as i32) as u16 & 0x8000) != 0 {
                    buttons.down_flags |= flag;
                }
            }
        });
        let thread_id = GetCurrentThreadId();
        let _ = ready_tx.send(Ok(thread_id));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = DestroyWindow(window);
    });
    let thread_id = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "启动 Windows 鼠标监听超时".to_string())??;
    *THREAD_ID.lock().map_err(|_| "Windows 鼠标监听状态锁失败")? = Some(thread_id);
    Ok(())
}

pub(super) fn stop() {
    if let Ok(mut thread_id) = THREAD_ID.lock() {
        if let Some(thread_id) = thread_id.take() {
            unsafe {
                let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub(super) fn ensure_enabled() -> Result<(), String> {
    THREAD_ID
        .lock()
        .map_err(|_| "Windows 鼠标监听状态锁失败")?
        .is_some()
        .then_some(())
        .ok_or_else(|| "Windows 全局鼠标监听未启动".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::RIM_TYPEKEYBOARD;
    use windows::Win32::UI::WindowsAndMessaging::RI_MOUSE_WHEEL;

    fn packet(flags: u32) -> RAWINPUT {
        let mut raw = RAWINPUT::default();
        raw.header.dwType = RIM_TYPEMOUSE.0;
        raw.header.dwSize = std::mem::size_of::<RAWINPUT>() as u32;
        raw.data.mouse.Anonymous.Anonymous.usButtonFlags = flags as u16;
        raw
    }

    fn feed(
        buttons: &mut RawMouseButtons,
        recognizer: &mut RapidClickRecognizer,
        flags: u32,
        at: Instant,
        x: f64,
        count: u8,
    ) -> Option<(i32, i32)> {
        let raw = packet(flags);
        let flags = mouse_button_flags(&raw, raw.header.dwSize)
            .unwrap()
            .unwrap();
        if !buttons.needs_sample(flags, false) {
            return None;
        }
        let mut result = None;
        buttons.push(flags, |down, pressed, released| {
            let detected = recognizer
                .push(
                    PointerSample {
                        x,
                        y: 80.0,
                        at,
                        button_down: down,
                        left_pressed: pressed,
                        left_released: released,
                        native_click_count: 0,
                        cursor_is_ibeam: false,
                    },
                    count,
                )
                .map(|trigger| trigger.position);
            if detected.is_some() {
                assert!(result.is_none(), "同一输入包不能重复触发");
                result = detected;
            }
        });
        result
    }

    #[test]
    fn queued_raw_edges_trigger_three_to_ten_clicks_without_mouse_motion() {
        // 即使处理消息时按钮已经全部松开，原始包仍保留每次按下和释放。
        for count in MIN_MOUSE_RAPID_CLICK_COUNT..=MAX_MOUSE_RAPID_CLICK_COUNT {
            let start = Instant::now();
            let mut buttons = RawMouseButtons::default();
            let mut recognizer = RapidClickRecognizer::default();
            for index in 0..count {
                let at = start + Duration::from_millis(index as u64 * 160);
                assert_eq!(
                    feed(
                        &mut buttons,
                        &mut recognizer,
                        RI_MOUSE_LEFT_BUTTON_DOWN,
                        at,
                        100.0,
                        count
                    ),
                    None
                );
                assert_eq!(
                    feed(
                        &mut buttons,
                        &mut recognizer,
                        RI_MOUSE_LEFT_BUTTON_UP,
                        at + Duration::from_millis(35),
                        100.0,
                        count
                    ),
                    (index + 1 == count).then_some((100, 80)),
                );
            }
            assert_eq!(buttons.down_flags, 0);
            assert_eq!(
                feed(
                    &mut buttons,
                    &mut recognizer,
                    RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_LEFT_BUTTON_UP,
                    start + Duration::from_millis(count as u64 * 160),
                    100.0,
                    count
                ),
                None
            );
        }
    }

    #[test]
    fn combined_press_and_release_packet_keeps_both_edges() {
        let mut buttons = RawMouseButtons::default();
        let mut events = Vec::new();
        buttons.push(
            RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_LEFT_BUTTON_UP,
            |down, pressed, released| {
                events.push((down, pressed, released));
            },
        );
        assert_eq!(events, [(true, true, false), (false, false, true)]);
        assert_eq!(buttons.down_flags, 0);
    }

    #[test]
    fn motion_and_wheel_packets_do_not_invent_button_edges() {
        for button in [
            RI_MOUSE_LEFT_BUTTON_DOWN,
            RI_MOUSE_RIGHT_BUTTON_DOWN,
            RI_MOUSE_MIDDLE_BUTTON_DOWN,
            RI_MOUSE_BUTTON_4_DOWN,
            RI_MOUSE_BUTTON_5_DOWN,
        ] {
            let mut buttons = RawMouseButtons::default();
            buttons.push(button, |down, _, _| assert!(down));
            for flags in [0, RI_MOUSE_WHEEL, 0] {
                buttons.push(flags, |down, pressed, released| {
                    assert_eq!((down, pressed, released), (true, false, false))
                });
            }
            buttons.push(button << 1, |down, pressed, released| {
                assert_eq!(
                    (down, pressed, released),
                    (false, false, button == RI_MOUSE_LEFT_BUTTON_DOWN)
                );
            });
        }
    }

    #[test]
    fn raw_button_state_preserves_drag_rejection_even_when_cursor_returns() {
        let start = Instant::now();
        let mut buttons = RawMouseButtons::default();
        let mut recognizer = RapidClickRecognizer::default();
        for index in 0..3 {
            let at = start + Duration::from_millis(index * 160);
            assert_eq!(
                feed(
                    &mut buttons,
                    &mut recognizer,
                    RI_MOUSE_LEFT_BUTTON_DOWN,
                    at,
                    100.0,
                    3
                ),
                None
            );
            assert_eq!(
                feed(
                    &mut buttons,
                    &mut recognizer,
                    0,
                    at + Duration::from_millis(10),
                    130.0,
                    3
                ),
                None
            );
            assert_eq!(
                feed(
                    &mut buttons,
                    &mut recognizer,
                    0,
                    at + Duration::from_millis(20),
                    100.0,
                    3
                ),
                None
            );
            assert_eq!(
                feed(
                    &mut buttons,
                    &mut recognizer,
                    RI_MOUSE_LEFT_BUTTON_UP,
                    at + Duration::from_millis(35),
                    100.0,
                    3
                ),
                None
            );
        }
        assert!(recognizer.clicks.is_empty());
    }

    #[test]
    fn raw_input_decoder_rejects_truncated_mouse_packets_and_ignores_other_devices() {
        let mut raw = packet(RI_MOUSE_LEFT_BUTTON_UP);
        assert_eq!(
            mouse_button_flags(&raw, raw.header.dwSize).unwrap(),
            Some(RI_MOUSE_LEFT_BUTTON_UP)
        );
        assert!(mouse_button_flags(&raw, 0).is_err());
        assert!(mouse_button_flags(&raw, raw.header.dwSize - 1).is_err());
        raw.header.dwType = RIM_TYPEKEYBOARD.0;
        assert_eq!(mouse_button_flags(&raw, raw.header.dwSize).unwrap(), None);
    }
}
