//! 非 KDE Wayland 的全局快捷键回退：xdg-desktop-portal GlobalShortcuts。
//! portal 绑定是异步的（首次会弹配置框），注册动作先入内存队列，后台线程合并批次后统一绑定。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{DynamicTuple, ObjectPath, OwnedObjectPath, OwnedValue};

use super::portal::{
    call_request, create_session, interface_available, next_token, owned_str, portal_request_path,
    register_host_app, PORTAL_DEST, PORTAL_PATH, SESSION_INTERFACE,
};

const SHORTCUTS_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";

type Callback = Arc<dyn Fn(bool) + Send + Sync>;

struct Action {
    friendly: String,
    shortcut: String,
    callback: Callback,
}

enum Command {
    Refresh,
    Capturing,
    Shutdown,
}

static ACTIONS: OnceLock<Mutex<HashMap<String, Action>>> = OnceLock::new();
static SENDER: OnceLock<Mutex<Option<Sender<Command>>>> = OnceLock::new();
static ACTIVE_SESSION: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static LISTENER_STARTED: OnceLock<()> = OnceLock::new();
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn actions() -> &'static Mutex<HashMap<String, Action>> {
    ACTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn active_session() -> &'static Mutex<Option<String>> {
    ACTIVE_SESSION.get_or_init(|| Mutex::new(None))
}

pub(crate) fn available() -> bool {
    interface_available(SHORTCUTS_IFACE)
}

pub(crate) fn register(
    action_unique: &str,
    action_friendly: &str,
    shortcut: &str,
    callback: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    actions()
        .lock()
        .map_err(|_| "portal 快捷键状态锁失败".to_string())?
        .insert(
            action_unique.to_string(),
            Action {
                friendly: action_friendly.to_string(),
                shortcut: shortcut.to_string(),
                callback: Arc::new(callback),
            },
        );
    ensure_worker()?;
    send(Command::Refresh);
    Ok(())
}

pub(crate) fn unregister(action_unique: &str) {
    if let Ok(mut map) = actions().lock() {
        map.remove(action_unique);
    }
    send(Command::Refresh);
}

pub(crate) fn set_capturing(active: bool) {
    CAPTURING.store(active, Ordering::Release);
    send(Command::Capturing);
}

pub(crate) fn shutdown() {
    send(Command::Shutdown);
}

fn send(command: Command) {
    if let Some(sender) = SENDER.get().and_then(|slot| slot.lock().ok()) {
        if let Some(sender) = sender.as_ref() {
            let _ = sender.send(command);
        }
    }
}

fn ensure_worker() -> Result<(), String> {
    let started = SENDER.get_or_init(|| Mutex::new(None));
    let mut guard = started
        .lock()
        .map_err(|_| "portal 快捷键发送端锁失败".to_string())?;
    if guard.is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    *guard = Some(tx);
    std::thread::Builder::new()
        .name("portal-hotkeys".into())
        .spawn(move || worker_loop(rx))
        .map_err(|error| format!("启动 portal 快捷键线程失败：{error}"))?;
    Ok(())
}

fn worker_loop(rx: Receiver<Command>) {
    let conn = match Connection::session() {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("[portal-hotkeys] 连接会话总线失败：{error}");
            return;
        }
    };
    if let Err(error) = register_host_app(&conn) {
        eprintln!("[portal-hotkeys] {error}");
    }
    let mut dirty = false;
    loop {
        let timeout = if dirty {
            Duration::from_millis(300)
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(timeout) {
            Ok(Command::Refresh) | Ok(Command::Capturing) => dirty = true,
            Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                close_session(&conn);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if dirty {
                    dirty = false;
                    rebind(&conn);
                }
            }
        }
    }
}

fn close_session(conn: &Connection) {
    let session = active_session().lock().ok().and_then(|mut slot| slot.take());
    let Some(session) = session else {
        return;
    };
    let Ok(path) = ObjectPath::try_from(session.as_str()) else {
        return;
    };
    let _ = conn.call_method(
        Some(PORTAL_DEST),
        path,
        Some(SESSION_INTERFACE),
        "Close",
        &DynamicTuple(()),
    );
}

fn rebind(conn: &Connection) {
    close_session(conn);
    if CAPTURING.load(Ordering::Acquire) {
        return;
    }
    let shortcuts: Vec<(String, HashMap<String, OwnedValue>)> = match actions().lock() {
        Ok(actions) if !actions.is_empty() => actions
            .iter()
            .map(|(id, action)| {
                let mut options: HashMap<String, OwnedValue> = HashMap::new();
                options.insert("description".into(), owned_str(action.friendly.clone()));
                if let Some(trigger) = portal_trigger(&action.shortcut) {
                    options.insert("preferred_trigger".into(), owned_str(trigger));
                }
                (id.clone(), options)
            })
            .collect(),
        Ok(_) => return,
        Err(_) => return,
    };
    let session = match create_session(conn, SHORTCUTS_IFACE, "sayit_gs") {
        Ok(session) => session,
        Err(error) => {
            eprintln!("[portal-hotkeys] 创建会话失败：{error}");
            return;
        }
    };
    let Ok(session_path) = ObjectPath::try_from(session.as_str()) else {
        eprintln!("[portal-hotkeys] 会话路径无效：{session}");
        return;
    };
    let token = next_token("sayit_gs_bind");
    let request_path = portal_request_path(conn, &token);
    let mut options: HashMap<String, OwnedValue> = HashMap::new();
    options.insert("handle_token".into(), owned_str(token));
    if let Err(error) = call_request(
        conn,
        SHORTCUTS_IFACE,
        "BindShortcuts",
        &request_path,
        &DynamicTuple((session_path, shortcuts, "", options)),
    ) {
        eprintln!("[portal-hotkeys] 绑定快捷键失败：{error}");
        let _ = ObjectPath::try_from(session.as_str()).map(|path| {
            let _ = conn.call_method(
                Some(PORTAL_DEST),
                path,
                Some(SESSION_INTERFACE),
                "Close",
                &DynamicTuple(()),
            );
        });
        return;
    }
    if let Ok(mut slot) = active_session().lock() {
        *slot = Some(session);
    }
    if LISTENER_STARTED.set(()).is_ok() {
        start_listener();
    }
}

fn start_listener() {
    for (signal, pressed) in [("Activated", true), ("Deactivated", false)] {
        let result = std::thread::Builder::new()
            .name(format!("portal-hotkey-{signal}"))
            .spawn(move || {
                let conn = match Connection::session() {
                    Ok(conn) => conn,
                    Err(error) => {
                        eprintln!("[portal-hotkeys] 信号监听连接失败：{error}");
                        return;
                    }
                };
                let proxy =
                    match Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, SHORTCUTS_IFACE) {
                        Ok(proxy) => proxy,
                        Err(error) => {
                            eprintln!("[portal-hotkeys] 创建信号代理失败：{error}");
                            return;
                        }
                    };
                let Ok(iterator) = proxy.receive_signal(signal) else {
                    eprintln!("[portal-hotkeys] 订阅 {signal} 失败");
                    return;
                };
                for message in iterator {
                    let Ok((session, shortcut_id, _timestamp, _options)) = message
                        .body()
                        .deserialize::<(OwnedObjectPath, String, i64, HashMap<String, OwnedValue>)>()
                    else {
                        continue;
                    };
                    dispatch_signal(&session.to_string(), &shortcut_id, pressed);
                }
            });
        if let Err(error) = result {
            eprintln!("[portal-hotkeys] 启动信号监听线程失败：{error}");
        }
    }
}

fn dispatch_signal(session_handle: &str, shortcut_id: &str, pressed: bool) {
    let active = active_session()
        .lock()
        .ok()
        .and_then(|slot| slot.clone());
    if active.as_deref() != Some(session_handle) {
        return;
    }
    let callback = actions().lock().ok().and_then(|map| {
        map.get(shortcut_id)
            .map(|action| Arc::clone(&action.callback))
    });
    if let Some(callback) = callback {
        callback(pressed);
    }
}

/// 将 Tauri 快捷键字符串翻译为 XDG shortcuts spec 的 preferred_trigger。
fn portal_trigger(shortcut: &str) -> Option<String> {
    let mut parts = shortcut.split('+').peekable();
    let mut modifiers = Vec::new();
    let mut key = None;
    while let Some(part) = parts.next() {
        if parts.peek().is_some() {
            match part {
                "Control" | "CommandOrControl" => modifiers.push("CTRL"),
                "Shift" => modifiers.push("SHIFT"),
                "Alt" => modifiers.push("ALT"),
                "Super" | "Meta" => modifiers.push("LOGO"),
                _ => return None,
            }
        } else {
            key = Some(part);
        }
    }
    let key = key?;
    let xkb_key = match key {
        "Space" => "space",
        "Enter" => "Return",
        "NumpadEnter" => "KP_Enter",
        "NumpadEqual" => "KP_Equal",
        "Tab" => "Tab",
        "Escape" => "Escape",
        "Backspace" => "BackSpace",
        "Backquote" => "grave",
        "Backslash" => "backslash",
        "Minus" => "minus",
        "Equal" => "equal",
        "BracketLeft" => "bracketleft",
        "BracketRight" => "bracketright",
        "Semicolon" => "semicolon",
        "Quote" => "apostrophe",
        "Comma" => "comma",
        "Period" => "period",
        "Slash" => "slash",
        "ArrowLeft" => "Left",
        "ArrowUp" => "Up",
        "ArrowRight" => "Right",
        "ArrowDown" => "Down",
        "Insert" => "Insert",
        "Delete" => "Delete",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Prior",
        "PageDown" => "Next",
        "Pause" => "Pause",
        "PrintScreen" => "Print",
        "NumLock" => "Num_Lock",
        "NumpadMultiply" => "KP_Multiply",
        "NumpadAdd" => "KP_Add",
        "NumpadSubtract" => "KP_Subtract",
        "NumpadDecimal" => "KP_Decimal",
        "NumpadDivide" => "KP_Divide",
        "Numpad0" => "KP_0",
        "Numpad1" => "KP_1",
        "Numpad2" => "KP_2",
        "Numpad3" => "KP_3",
        "Numpad4" => "KP_4",
        "Numpad5" => "KP_5",
        "Numpad6" => "KP_6",
        "Numpad7" => "KP_7",
        "Numpad8" => "KP_8",
        "Numpad9" => "KP_9",
        "KeyA" | "A" => "a",
        "KeyB" | "B" => "b",
        "KeyC" | "C" => "c",
        "KeyD" | "D" => "d",
        "KeyE" | "E" => "e",
        "KeyF" | "F" => "f",
        "KeyG" | "G" => "g",
        "KeyH" | "H" => "h",
        "KeyI" | "I" => "i",
        "KeyJ" | "J" => "j",
        "KeyK" | "K" => "k",
        "KeyL" | "L" => "l",
        "KeyM" | "M" => "m",
        "KeyN" | "N" => "n",
        "KeyO" | "O" => "o",
        "KeyP" | "P" => "p",
        "KeyQ" | "Q" => "q",
        "KeyR" | "R" => "r",
        "KeyS" | "S" => "s",
        "KeyT" | "T" => "t",
        "KeyU" | "U" => "u",
        "KeyV" | "V" => "v",
        "KeyW" | "W" => "w",
        "KeyX" | "X" => "x",
        "KeyY" | "Y" => "y",
        "KeyZ" | "Z" => "z",
        "Digit0" | "0" => "0",
        "Digit1" | "1" => "1",
        "Digit2" | "2" => "2",
        "Digit3" | "3" => "3",
        "Digit4" | "4" => "4",
        "Digit5" | "5" => "5",
        "Digit6" | "6" => "6",
        "Digit7" | "7" => "7",
        "Digit8" | "8" => "8",
        "Digit9" | "9" => "9",
        other if other.len() >= 2 && other.starts_with('F') && other[1..].parse::<u8>().is_ok() => {
            other
        }
        _ => return None,
    };
    if modifiers.is_empty() {
        Some(xkb_key.to_string())
    } else {
        Some(format!("{}+{}", modifiers.join("+"), xkb_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_preferred_triggers() {
        assert_eq!(
            portal_trigger("Control+Shift+Space").as_deref(),
            Some("CTRL+SHIFT+space")
        );
        assert_eq!(portal_trigger("Super+Q").as_deref(), Some("LOGO+q"));
        assert_eq!(portal_trigger("F8").as_deref(), Some("F8"));
        assert_eq!(portal_trigger("Backquote").as_deref(), Some("grave"));
    }
}
