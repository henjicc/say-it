//! KDE 全局快捷键：直接使用 KGlobalAccel D-Bus 服务（KDE Wayland 下由合成器原生抓键）。
//!
//! 动作以 component `sayit` 注册到 KGlobalAccel，按键事件由 KWin 在系统层触发，
//! 不依赖 XWayland 的 XGrabKey；用户也可以在系统设置「快捷键」里看到并修改。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use zbus::blocking::Connection;
use zbus::zvariant::DynamicTuple;

const SERVICE: &str = "org.kde.kglobalaccel";
const OBJECT_PATH: &str = "/kglobalaccel";
const INTERFACE: &str = "org.kde.KGlobalAccel";
const COMPONENT_UNIQUE: &str = "sayit";
const COMPONENT_FRIENDLY: &str = "说吧!";
const COMPONENT_PATH: &str = "/component/sayit";
const COMPONENT_INTERFACE: &str = "org.kde.kglobalaccel.Component";
const FLAG_NO_AUTOLOADING: u32 = 0x4;
/// kglobalacceld 只有在该标志置位时才把动作视为“有客户端在场”并真正向 KWin 抢键；
/// 缺了它 setShortcut 虽然返回成功，但真实按键不会触发，只能靠 invokeShortcut 调起。
const FLAG_SET_PRESENT: u32 = 0x2;
const SET_SHORTCUT_FLAGS: u32 = FLAG_SET_PRESENT | FLAG_NO_AUTOLOADING;

type Callback = Arc<dyn Fn(bool) + Send + Sync + 'static>;

struct RegisteredAction {
    action_id: Vec<String>,
    keys: Vec<i32>,
    callback: Callback,
}

static ACTIONS: OnceLock<Mutex<HashMap<String, RegisteredAction>>> = OnceLock::new();
static CONNECTION: OnceLock<Option<Connection>> = OnceLock::new();
static SIGNALS_STARTED: OnceLock<()> = OnceLock::new();
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn actions() -> &'static Mutex<HashMap<String, RegisteredAction>> {
    ACTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_kde_session() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let session_desktop = std::env::var("XDG_SESSION_DESKTOP").unwrap_or_default();
    desktop.to_ascii_uppercase().contains("KDE")
        || session_desktop.to_ascii_lowercase().contains("kde")
}

fn connection() -> Option<&'static Connection> {
    CONNECTION
        .get_or_init(|| {
            if !is_kde_session() || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
                return None;
            }
            let conn = Connection::session().ok()?;
            // 确认 KGlobalAccel 服务可激活可用。
            conn.call_method(
                Some(SERVICE),
                OBJECT_PATH,
                Some(INTERFACE),
                "allComponents",
                &DynamicTuple(()),
            )
            .ok()?;
            // 上一次进程异常退出时可能残留本组件的快捷键项，注册前先清理没有客户端的残留项。
            let _ = conn.call_method(
                Some(SERVICE),
                COMPONENT_PATH,
                Some(COMPONENT_INTERFACE),
                "cleanUp",
                &DynamicTuple(()),
            );
            Some(conn)
        })
        .as_ref()
}

pub(crate) fn available() -> bool {
    connection().is_some()
}

fn dispatch(action_unique: &str, pressed: bool) {
    let callback = actions().lock().ok().and_then(|map| {
        map.get(action_unique)
            .map(|action| Arc::clone(&action.callback))
    });
    if let Some(callback) = callback {
        callback(pressed);
    }
}

fn start_signal_threads() -> Result<(), String> {
    if SIGNALS_STARTED.set(()).is_err() {
        return Ok(());
    }
    for pressed in [true, false] {
        std::thread::Builder::new()
            .name(format!(
                "kde-hotkey-{}",
                if pressed { "pressed" } else { "released" }
            ))
            .spawn(move || {
                let conn = match Connection::session() {
                    Ok(conn) => conn,
                    Err(error) => {
                        eprintln!("[kde-hotkey] connect failed: {error}");
                        return;
                    }
                };
                let proxy = match zbus::blocking::Proxy::new(
                    &conn,
                    SERVICE,
                    COMPONENT_PATH,
                    COMPONENT_INTERFACE,
                ) {
                    Ok(proxy) => proxy,
                    Err(error) => {
                        eprintln!("[kde-hotkey] proxy failed: {error}");
                        return;
                    }
                };
                let signal_name = if pressed {
                    "globalShortcutPressed"
                } else {
                    "globalShortcutReleased"
                };
                let Ok(iterator) = proxy.receive_signal(signal_name) else {
                    eprintln!("[kde-hotkey] receive {signal_name} failed");
                    return;
                };
                for message in iterator {
                    let Ok((_component, action_unique, _timestamp)) =
                        message.body().deserialize::<(String, String, i64)>()
                    else {
                        continue;
                    };
                    dispatch(&action_unique, pressed);
                }
            })
            .map_err(|error| format!("启动 KDE 快捷键监听线程失败：{error}"))?;
    }
    Ok(())
}

fn action_id(action_unique: &str, action_friendly: &str) -> Vec<String> {
    vec![
        COMPONENT_UNIQUE.to_string(),
        action_unique.to_string(),
        COMPONENT_FRIENDLY.to_string(),
        action_friendly.to_string(),
    ]
}

fn do_register(conn: &Connection, action_id: &[String]) -> Result<(), String> {
    conn.call_method(
        Some(SERVICE),
        OBJECT_PATH,
        Some(INTERFACE),
        "doRegister",
        &DynamicTuple((action_id,)),
    )
    .map_err(|error| format!("KGlobalAccel 注册动作失败：{error}"))?;
    Ok(())
}

fn set_shortcut(conn: &Connection, action_id: &[String], keys: &[i32]) -> Result<Vec<i32>, String> {
    let reply = conn
        .call_method(
            Some(SERVICE),
            OBJECT_PATH,
            Some(INTERFACE),
            "setShortcut",
            &DynamicTuple((action_id, keys, SET_SHORTCUT_FLAGS)),
        )
        .map_err(|error| format!("KGlobalAccel 设置快捷键失败：{error}"))?;
    reply
        .body()
        .deserialize::<Vec<i32>>()
        .map_err(|error| format!("解析 KGlobalAccel 快捷键返回值失败：{error}"))
}

fn set_inactive(conn: &Connection, action_id: &[String]) -> Result<(), String> {
    conn.call_method(
        Some(SERVICE),
        OBJECT_PATH,
        Some(INTERFACE),
        "setInactive",
        &DynamicTuple((action_id,)),
    )
    .map_err(|error| format!("KGlobalAccel 暂停快捷键失败：{error}"))?;
    Ok(())
}

fn unregister_remote(conn: &Connection, action_unique: &str) -> Result<(), String> {
    conn.call_method(
        Some(SERVICE),
        OBJECT_PATH,
        Some(INTERFACE),
        "unregister",
        &DynamicTuple((COMPONENT_UNIQUE, action_unique)),
    )
    .map_err(|error| format!("KGlobalAccel 注销快捷键失败：{error}"))?;
    Ok(())
}

pub(crate) fn register(
    action_unique: &str,
    action_friendly: &str,
    accelerator: &str,
    callback: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    let conn = connection().ok_or_else(|| "KGlobalAccel 不可用".to_string())?;
    let qt_key = parse_accelerator(accelerator)
        .ok_or_else(|| format!("当前平台不支持这个快捷键：{accelerator}"))?;
    let keys = vec![qt_key as i32];
    start_signal_threads()?;
    let action_id = action_id(action_unique, action_friendly);
    do_register(conn, &action_id)?;
    let returned = set_shortcut(conn, &action_id, &keys)?;
    if returned != keys {
        let _ = unregister_remote(conn, action_unique);
        return Err(format!("快捷键 {accelerator} 已被系统占用"));
    }
    if CAPTURING.load(Ordering::Acquire) {
        let _ = set_inactive(conn, &action_id);
    }
    let mut guard = actions()
        .lock()
        .map_err(|_| "KDE 快捷键状态锁失败".to_string())?;
    guard.insert(
        action_unique.to_string(),
        RegisteredAction {
            action_id,
            keys,
            callback: Arc::new(callback),
        },
    );
    Ok(())
}

pub(crate) fn unregister(action_unique: &str) {
    let Some(conn) = connection() else {
        return;
    };
    if let Ok(mut guard) = actions().lock() {
        guard.remove(action_unique);
    }
    let _ = unregister_remote(conn, action_unique);
}

pub(crate) fn set_capturing(capturing: bool) {
    if CAPTURING.swap(capturing, Ordering::AcqRel) == capturing {
        return;
    }
    let Some(conn) = connection() else {
        return;
    };
    let snapshot: Vec<(Vec<String>, Vec<i32>)> = actions()
        .lock()
        .ok()
        .map(|guard| {
            guard
                .values()
                .map(|action| (action.action_id.clone(), action.keys.clone()))
                .collect()
        })
        .unwrap_or_default();
    for (action_id, keys) in snapshot {
        if capturing {
            let _ = set_inactive(conn, &action_id);
        } else {
            let _ = set_shortcut(conn, &action_id, &keys);
        }
    }
}

pub(crate) fn clear_all() {
    let names: Vec<String> = actions()
        .lock()
        .ok()
        .map(|guard| guard.keys().cloned().collect())
        .unwrap_or_default();
    for name in names {
        unregister(&name);
    }
}

fn parse_accelerator(accelerator: &str) -> Option<u32> {
    let mut modifiers = 0u32;
    let mut key = None;
    for token in accelerator.split('+') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => modifiers |= 0x0400_0000,
            "shift" => modifiers |= 0x0200_0000,
            "alt" | "option" => modifiers |= 0x0800_0000,
            "super" | "meta" | "win" | "command" | "cmd" | "commandorcontrol" => {
                modifiers |= 0x1000_0000
            }
            _ => {
                if key.is_some() {
                    return None;
                }
                key = Some(qt_key_code(token)?);
            }
        }
    }
    key.map(|key| modifiers | key)
}

fn qt_key_code(token: &str) -> Option<u32> {
    let named = match token {
        "CapsLock" => Some(0x0100_0024),
        "Space" => Some(0x20),
        "Enter" => Some(0x0100_0004),
        "NumpadEnter" => Some(0x0100_0005),
        "Tab" => Some(0x0100_0001),
        "Escape" => Some(0x0100_0000),
        "Backspace" => Some(0x0100_0003),
        "Delete" => Some(0x0100_0007),
        "Insert" => Some(0x0100_0006),
        "Home" => Some(0x0100_0010),
        "End" => Some(0x0100_0011),
        "PageUp" => Some(0x0100_0016),
        "PageDown" => Some(0x0100_0017),
        "ArrowLeft" => Some(0x0100_0012),
        "ArrowUp" => Some(0x0100_0013),
        "ArrowRight" => Some(0x0100_0014),
        "ArrowDown" => Some(0x0100_0015),
        "Pause" => Some(0x0100_0008),
        "PrintScreen" => Some(0x0100_0009),
        "NumLock" => Some(0x0100_0025),
        "Backquote" => Some(0x60),
        "Backslash" => Some(0x5c),
        "Minus" => Some(0x2d),
        "Equal" => Some(0x3d),
        "BracketLeft" => Some(0x5b),
        "BracketRight" => Some(0x5d),
        "Semicolon" => Some(0x3b),
        "Quote" => Some(0x27),
        "Comma" => Some(0x2c),
        "Period" => Some(0x2e),
        "Slash" => Some(0x2f),
        "NumpadMultiply" => Some(0x2a),
        "NumpadAdd" => Some(0x2b),
        "NumpadSubtract" => Some(0x2d),
        "NumpadDecimal" => Some(0x2e),
        "NumpadDivide" => Some(0x2f),
        "NumpadEqual" => Some(0x3d),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    if let Some(rest) = token.strip_prefix("Numpad") {
        if rest.len() == 1 {
            let ch = rest.as_bytes()[0];
            if ch.is_ascii_digit() {
                return Some(ch as u32);
            }
        }
    }
    if let Some(rest) = token.strip_prefix('F') {
        if let Ok(number) = rest.parse::<u32>() {
            if (1..=35).contains(&number) {
                return Some(0x0100_0030 + number - 1);
            }
        }
    }
    if token.len() == 1 {
        let ch = token.as_bytes()[0];
        if ch.is_ascii_alphanumeric() {
            return Some(ch.to_ascii_uppercase() as u32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_accelerators() {
        assert_eq!(parse_accelerator("Control+Shift+D"), Some(0x0600_0044));
        assert_eq!(parse_accelerator("F9"), Some(0x0100_0038));
        assert_eq!(parse_accelerator("Super+Space"), Some(0x1000_0020));
        assert_eq!(
            parse_accelerator("Control+Shift+Backquote"),
            Some(0x0600_0060)
        );
        assert_eq!(parse_accelerator("Control+Shift+NotAKey"), None);
    }
}
