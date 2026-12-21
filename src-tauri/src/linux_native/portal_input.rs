//! 非 KDE Wayland 的输入注入回退：通过 xdg-desktop-portal RemoteDesktop 会话发送键盘事件。
//! 首次使用时 portal 会弹出授权框（GNOME/KDE 等实现一致），会话权限保留到本次进程退出。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::{DynamicTuple, ObjectPath, OwnedValue};

use super::input::{
    char_keysym, KEY_CONTROL_L, KEY_LEFT, KEY_RETURN, KEY_RIGHT, KEY_SHIFT_L,
};
use super::portal::{
    call_request, create_session, next_token, owned_str, portal_request_path, register_host_app,
    value_u32, PORTAL_DEST, PORTAL_PATH,
};

const REMOTE_DESKTOP_IFACE: &str = "org.freedesktop.portal.RemoteDesktop";
const KEYBOARD_DEVICE: u32 = 1;
const KEY_PRESSED: u32 = 1;
const KEY_RELEASED: u32 = 0;

struct RemoteSession {
    conn: Connection,
    session: String,
}

enum PortalInputState {
    Uninitialized,
    Ready(RemoteSession),
    Failed,
}

impl PortalInputState {
    fn session(&mut self) -> Option<&mut RemoteSession> {
        if matches!(self, Self::Uninitialized) {
            match RemoteSession::connect() {
                Ok(session) => *self = Self::Ready(session),
                Err(error) => {
                    eprintln!("[portal-input] {error}");
                    *self = Self::Failed;
                    return None;
                }
            }
        }
        match self {
            Self::Ready(session) => Some(session),
            _ => None,
        }
    }
}

static STATE: OnceLock<Mutex<PortalInputState>> = OnceLock::new();

impl RemoteSession {
    fn connect() -> Result<Self, String> {
        let conn = Connection::session().map_err(|error| format!("连接 D-Bus 失败：{error}"))?;
        // 安装版本有 desktop 文件，登记后 portal 能显示应用名；直接从源码运行没有 desktop 文件时
        // 退回空 app id 也能工作，不能让登记失败阻断输入。
        if let Err(error) = register_host_app(&conn) {
            eprintln!("[portal-input] {error}");
        }
        let session = create_session(&conn, REMOTE_DESKTOP_IFACE, "sayit_remote")?;

        let token = next_token("sayit_remote_select");
        let request_path = portal_request_path(&conn, &token);
        let mut options: HashMap<String, OwnedValue> = HashMap::new();
        options.insert("handle_token".into(), owned_str(token));
        options.insert("types".into(), OwnedValue::from(KEYBOARD_DEVICE));
        // 保留到本次进程退出，后续输入不用反复授权。
        options.insert("persist_mode".into(), OwnedValue::from(1u32));
        let session_path = ObjectPath::try_from(session.as_str())
            .map_err(|error| format!("session_handle 无效：{error}"))?;
        call_request(
            &conn,
            REMOTE_DESKTOP_IFACE,
            "SelectDevices",
            &request_path,
            &DynamicTuple((session_path, options)),
        )?;

        let token = next_token("sayit_remote_start");
        let request_path = portal_request_path(&conn, &token);
        let mut options: HashMap<String, OwnedValue> = HashMap::new();
        options.insert("handle_token".into(), owned_str(token));
        let session_path = ObjectPath::try_from(session.as_str())
            .map_err(|error| format!("session_handle 无效：{error}"))?;
        let results = call_request(
            &conn,
            REMOTE_DESKTOP_IFACE,
            "Start",
            &request_path,
            &DynamicTuple((session_path, "", options)),
        )?;
        if let Some(devices) = results.get("devices").and_then(value_u32) {
            if devices & KEYBOARD_DEVICE == 0 {
                return Err("portal 未授予键盘控制权限".into());
            }
        }
        Ok(Self { conn, session })
    }

    fn notify(&self, keysym: u32, state: u32) -> Result<(), String> {
        let session = ObjectPath::try_from(self.session.as_str())
            .map_err(|error| format!("session_handle 无效：{error}"))?;
        let options: HashMap<String, OwnedValue> = HashMap::new();
        // libportal/portal 规范里 keysym 是有符号 i32，GNOME portal 严格校验签名。
        let keysym = i32::try_from(keysym)
            .map_err(|_| format!("无效的 XKB keysym：{keysym}"))?;
        self.conn
            .call_method(
                Some(PORTAL_DEST),
                PORTAL_PATH,
                Some(REMOTE_DESKTOP_IFACE),
                "NotifyKeyboardKeysym",
                &DynamicTuple((session, options, keysym, state)),
            )
            .map_err(|error| format!("RemoteDesktop 发送键盘事件失败：{error}"))?;
        Ok(())
    }

    fn tap(&self, keysym: u32) -> Result<(), String> {
        self.notify(keysym, KEY_PRESSED)?;
        std::thread::sleep(Duration::from_millis(4));
        self.notify(keysym, KEY_RELEASED)
    }

    fn type_text(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            self.tap(char_keysym(c))?;
        }
        Ok(())
    }

    fn chord(&mut self, modifiers: &[u32], key: u32) -> Result<(), String> {
        for modifier in modifiers {
            self.notify(*modifier, KEY_PRESSED)?;
        }
        std::thread::sleep(Duration::from_millis(20));
        self.notify(key, KEY_PRESSED)?;
        std::thread::sleep(Duration::from_millis(15));
        self.notify(key, KEY_RELEASED)?;
        for modifier in modifiers.iter().rev() {
            self.notify(*modifier, KEY_RELEASED)?;
        }
        Ok(())
    }

    fn select_left(&mut self, steps: usize) -> Result<(), String> {
        self.notify(KEY_SHIFT_L, KEY_PRESSED)?;
        std::thread::sleep(Duration::from_millis(20));
        for _ in 0..steps {
            self.notify(KEY_LEFT, KEY_PRESSED)?;
            std::thread::sleep(Duration::from_millis(8));
            self.notify(KEY_LEFT, KEY_RELEASED)?;
            std::thread::sleep(Duration::from_millis(8));
        }
        self.notify(KEY_SHIFT_L, KEY_RELEASED)
    }
}

fn with_portal<T>(
    action: impl FnOnce(&mut RemoteSession) -> Result<T, String>,
) -> Option<Result<T, String>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none()
        && !std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value == "wayland")
    {
        return None;
    }
    let cell = STATE.get_or_init(|| Mutex::new(PortalInputState::Uninitialized));
    let mut guard = cell.lock().ok()?;
    let session = guard.session()?;
    Some(action(session))
}

pub(crate) fn type_text(text: &str) -> Option<Result<(), String>> {
    with_portal(|session| session.type_text(text))
}

pub(crate) fn paste_shortcut() -> Option<Result<(), String>> {
    with_portal(|session| session.chord(&[KEY_CONTROL_L], 'v' as u32))
}

pub(crate) fn copy_shortcut() -> Option<Result<(), String>> {
    with_portal(|session| session.chord(&[KEY_CONTROL_L], 'c' as u32))
}

pub(crate) fn press_enter() -> Option<Result<(), String>> {
    with_portal(|session| session.tap(KEY_RETURN))
}

pub(crate) fn move_caret(steps: usize, select: bool) -> Option<Result<(), String>> {
    with_portal(|session| {
        if select {
            session.select_left(steps)
        } else {
            session.tap(KEY_RIGHT)
        }
    })
}

