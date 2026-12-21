//! Linux 输入注入：
//! - KDE Wayland：原生 `org_kde_kwin_fake_input` v6（`keyboard_keysym` 支持任意 Unicode 与修饰键）
//! - X11 / 其它：回退到 enigo 的 x11rb 后端（纯 Rust，不依赖 libxdo）

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use enigo::{
    Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings as EnigoSettings,
};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

mod fake_input_protocol {
    #![allow(
        dead_code,
        non_camel_case_types,
        non_snake_case,
        non_upper_case_globals,
        unused_imports
    )]
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/fake-input.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/fake-input.xml");
}

use fake_input_protocol::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

const WL_STATE_PRESSED: u32 = 1;
const WL_STATE_RELEASED: u32 = 0;

// XKB keysyms
pub(crate) const KEY_RETURN: u32 = 0xff0d;
pub(crate) const KEY_TAB: u32 = 0xff09;
pub(crate) const KEY_LEFT: u32 = 0xff51;
pub(crate) const KEY_RIGHT: u32 = 0xff53;
pub(crate) const KEY_SHIFT_L: u32 = 0xffe1;
pub(crate) const KEY_CONTROL_L: u32 = 0xffe3;

struct WaylandState;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinFakeInput, ()> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &OrgKdeKwinFakeInput,
        _event: fake_input_protocol::org_kde_kwin_fake_input::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

struct KdeInput {
    _conn: Connection,
    queue: EventQueue<WaylandState>,
    state: WaylandState,
    proxy: OrgKdeKwinFakeInput,
}

impl KdeInput {
    fn connect() -> Result<Self, String> {
        let conn =
            Connection::connect_to_env().map_err(|error| format!("连接 Wayland 失败：{error}"))?;
        let (globals, queue) = registry_queue_init::<WaylandState>(&conn)
            .map_err(|error| format!("读取 Wayland globals 失败：{error}"))?;
        let qh = queue.handle();
        let proxy = globals
            .bind::<OrgKdeKwinFakeInput, WaylandState, _>(&qh, 6..=6, ())
            .map_err(|error| format!("KWin 未提供 org_kde_kwin_fake_input v6：{error}"))?;
        let mut input = Self {
            _conn: conn,
            queue,
            state: WaylandState,
            proxy,
        };
        input
            .queue
            .roundtrip(&mut input.state)
            .map_err(|error| format!("Wayland roundtrip 失败：{error}"))?;
        input
            .proxy
            .authenticate("SayIt".to_string(), "语音输入与粘贴".to_string());
        input
            .queue
            .roundtrip(&mut input.state)
            .map_err(|error| format!("Wayland 认证失败：{error}"))?;
        Ok(input)
    }

    fn keyboard_keysym(&mut self, keysym: u32, state: u32) {
        self.proxy.keyboard_keysym(keysym, state);
    }

    fn sync(&mut self) -> Result<(), String> {
        self.queue
            .roundtrip(&mut self.state)
            .map(|_| ())
            .map_err(|error| format!("Wayland 同步失败：{error}"))
    }

    fn type_text(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            let keysym = char_keysym(c);
            self.keyboard_keysym(keysym, WL_STATE_PRESSED);
            self.sync()?;
            self.keyboard_keysym(keysym, WL_STATE_RELEASED);
            self.sync()?;
        }
        Ok(())
    }

    /// 组合键：修饰键与按键之间必须留出时间。
    /// Wayland 的修饰键状态由独立的 wl_keyboard.modifiers 事件同步，整批一次发出时
    /// 客户端常在修饰键状态更新前就收到按键，Ctrl+V 会退化成单按 v。
    fn chord(&mut self, modifiers: &[u32], key: u32) -> Result<(), String> {
        for modifier in modifiers {
            self.keyboard_keysym(*modifier, WL_STATE_PRESSED);
        }
        self.sync()?;
        std::thread::sleep(Duration::from_millis(20));
        self.keyboard_keysym(key, WL_STATE_PRESSED);
        self.sync()?;
        std::thread::sleep(Duration::from_millis(15));
        self.keyboard_keysym(key, WL_STATE_RELEASED);
        self.sync()?;
        for modifier in modifiers.iter().rev() {
            self.keyboard_keysym(*modifier, WL_STATE_RELEASED);
        }
        self.sync()?;
        Ok(())
    }

    fn press_key(&mut self, key: u32) -> Result<(), String> {
        self.keyboard_keysym(key, WL_STATE_PRESSED);
        self.sync()?;
        std::thread::sleep(Duration::from_millis(12));
        self.keyboard_keysym(key, WL_STATE_RELEASED);
        self.sync()
    }

    fn select_left(&mut self, steps: usize) -> Result<(), String> {
        self.keyboard_keysym(KEY_SHIFT_L, WL_STATE_PRESSED);
        self.sync()?;
        std::thread::sleep(Duration::from_millis(20));
        for _ in 0..steps {
            self.keyboard_keysym(KEY_LEFT, WL_STATE_PRESSED);
            self.sync()?;
            std::thread::sleep(Duration::from_millis(8));
            self.keyboard_keysym(KEY_LEFT, WL_STATE_RELEASED);
            self.sync()?;
            std::thread::sleep(Duration::from_millis(8));
        }
        self.keyboard_keysym(KEY_SHIFT_L, WL_STATE_RELEASED);
        self.sync()
    }

    fn click_at(&mut self, x: i32, y: i32) -> Result<(), String> {
        self.proxy
            .pointer_motion_absolute(f64::from(x), f64::from(y));
        self.proxy.button(0x110, WL_STATE_PRESSED); // BTN_LEFT
        self.proxy.button(0x110, WL_STATE_RELEASED);
        self.sync()
    }
}

static KDE_INPUT: OnceLock<Mutex<Option<KdeInput>>> = OnceLock::new();
static KDE_FAILED: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value == "wayland")
}

/// portal RemoteDesktop 的 keysym 注入只覆盖系统键位表，Unicode 字符会被静默丢弃；
/// 非 KDE 的 Wayland 会话遇到非 ASCII 文本应改走粘贴并还原剪贴板。
pub(crate) fn portal_input_needs_paste(text: &str) -> bool {
    if !is_wayland_session() || text.is_ascii() {
        return false;
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    !desktop
        .split(':')
        .any(|entry| entry.eq_ignore_ascii_case("KDE"))
}

/// 尝试用 KDE Wayland 原生协议执行；非 Wayland / 非 KDE / 未实现 v6 时返回 `None` 让调用方走 X11 兜底。
fn with_kde<T>(
    action: impl FnOnce(&mut KdeInput) -> Result<T, String>,
) -> Option<Result<T, String>> {
    if !is_wayland_session() || KDE_FAILED.load(Ordering::Relaxed) {
        return None;
    }
    let cell = KDE_INPUT.get_or_init(|| Mutex::new(None));
    let mut guard = match cell.lock() {
        Ok(guard) => guard,
        Err(_) => return None,
    };
    if guard.is_none() {
        match KdeInput::connect() {
            Ok(input) => *guard = Some(input),
            Err(error) => {
                KDE_FAILED.store(true, Ordering::Relaxed);
                eprintln!("[linux-input] {error}，回退 X11 注入");
                return None;
            }
        }
    }
    let input = guard.as_mut()?;
    Some(action(input))
}

pub(crate) fn char_keysym(c: char) -> u32 {
    match c {
        '\n' | '\r' => KEY_RETURN,
        '\t' => KEY_TAB,
        c if (c as u32) <= 0xFF => c as u32,
        c => 0x0100_0000 | (c as u32),
    }
}

fn enigo() -> Result<Enigo, String> {
    Enigo::new(&EnigoSettings::default()).map_err(|error| format!("初始化 X11 输入失败：{error}"))
}

pub(crate) fn type_text(text: &str) -> Result<(), String> {
    if let Some(result) = with_kde(|input| input.type_text(text)) {
        return result;
    }
    if let Some(result) = crate::linux_native::portal_input::type_text(text) {
        return result;
    }
    let mut enigo = enigo()?;
    enigo
        .text(text)
        .map_err(|error| format!("模拟输入失败：{error}"))
}

pub(crate) fn paste_shortcut() -> Result<(), String> {
    if let Some(result) = with_kde(|input| input.chord(&[KEY_CONTROL_L], 'v' as u32)) {
        return result;
    }
    if let Some(result) = crate::linux_native::portal_input::paste_shortcut() {
        return result;
    }
    let mut enigo = enigo()?;
    enigo
        .key(Key::Control, Direction::Press)
        .map_err(|error| format!("模拟粘贴失败：{error}"))?;
    let click = enigo
        .key(Key::Unicode('v'), Direction::Click)
        .map_err(|error| format!("模拟粘贴失败：{error}"));
    let release = enigo
        .key(Key::Control, Direction::Release)
        .map_err(|error| format!("释放粘贴按键失败：{error}"));
    click?;
    release
}

pub(crate) fn copy_shortcut() -> Result<(), String> {
    if let Some(result) = with_kde(|input| input.chord(&[KEY_CONTROL_L], 'c' as u32)) {
        return result;
    }
    if let Some(result) = crate::linux_native::portal_input::copy_shortcut() {
        return result;
    }
    let mut enigo = enigo()?;
    enigo
        .key(Key::Control, Direction::Press)
        .map_err(|error| format!("模拟复制失败：{error}"))?;
    let click = enigo
        .key(Key::Unicode('c'), Direction::Click)
        .map_err(|error| format!("模拟复制失败：{error}"));
    let release = enigo
        .key(Key::Control, Direction::Release)
        .map_err(|error| format!("释放复制按键失败：{error}"));
    click?;
    release
}

pub(crate) fn press_enter() -> Result<(), String> {
    if let Some(result) = with_kde(|input| input.press_key(KEY_RETURN)) {
        return result;
    }
    if let Some(result) = crate::linux_native::portal_input::press_enter() {
        return result;
    }
    let mut enigo = enigo()?;
    enigo
        .key(Key::Return, Direction::Click)
        .map_err(|error| format!("模拟回车失败：{error}"))
}

pub(crate) fn move_caret(steps: usize, select: bool) -> Result<(), String> {
    if select {
        if let Some(result) = with_kde(|input| input.select_left(steps)) {
            return result;
        }
    } else if let Some(result) = with_kde(|input| input.press_key(KEY_RIGHT)) {
        return result;
    }
    if let Some(result) = crate::linux_native::portal_input::move_caret(steps, select) {
        return result;
    }

    let mut enigo = enigo()?;
    if !select {
        return enigo
            .key(Key::RightArrow, Direction::Click)
            .map_err(|error| format!("模拟按键失败：{error}"));
    }
    enigo
        .key(Key::Shift, Direction::Press)
        .map_err(|error| format!("模拟按键失败：{error}"))?;
    let clicks = (0..steps).try_for_each(|_| {
        enigo
            .key(Key::LeftArrow, Direction::Click)
            .map_err(|error| format!("模拟按键失败：{error}"))
    });
    let release = enigo
        .key(Key::Shift, Direction::Release)
        .map_err(|error| format!("释放按键失败：{error}"));
    clicks.and(release)
}

pub(crate) fn cursor_location() -> Option<(i32, i32)> {
    if let Some((x, y)) = crate::linux_native::kwin::cursor_position() {
        return Some((x, y));
    }
    x11_cursor_position()
}

fn x11_cursor_position() -> Option<(i32, i32)> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen_num)?.root;
    let reply = conn.query_pointer(root).ok()?.reply().ok()?;
    Some((reply.root_x as i32, reply.root_y as i32))
}

pub(crate) fn click_at(x: i32, y: i32) -> Result<(), String> {
    if let Some(result) = with_kde(|input| input.click_at(x, y)) {
        return result;
    }
    let mut enigo = enigo()?;
    enigo
        .move_mouse(x, y, Coordinate::Abs)
        .map_err(|error| format!("移动鼠标失败：{error}"))?;
    enigo
        .button(Button::Left, Direction::Click)
        .map_err(|error| format!("模拟点击失败：{error}"))
}
