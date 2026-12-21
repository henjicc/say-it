//! Linux 前台窗口目标与身份：
//! - KDE Wayland：活动窗口/窗口列表来自 KWin 脚本桥接。
//! - wlroots Wayland（Sway/Hyprland）：通过 wlr-foreign-toplevel 读取活动窗口并可激活窗口。
//! - X11：窗口元信息与窗口激活走 x11rb（EWMH）。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::model::{ActivationTarget, AppIdentity};
use crate::linux_native::{kwin, wlr};

fn hash_uuid(uuid: &str) -> isize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in uuid.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let value = hash as isize;
    if value == 0 {
        1
    } else {
        value
    }
}

fn proc_process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    if let Some(name) = exe
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
    {
        return Some(name.to_string());
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let trimmed = comm.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn desktop_display_name(desktop_file: &str) -> Option<String> {
    let desktop_file = desktop_file.trim();
    if desktop_file.is_empty() {
        return None;
    }
    let file_name = if desktop_file.ends_with(".desktop") {
        desktop_file.to_string()
    } else {
        format!("{desktop_file}.desktop")
    };
    let mut roots = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(data_home));
    } else if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(home).join(".local/share"));
    }
    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    roots.extend(
        data_dirs
            .to_string_lossy()
            .split(':')
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from),
    );
    let paths = roots
        .into_iter()
        .map(|root| root.join("applications").join(&file_name));
    for path in paths {
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in content.lines() {
            if let Some(name) = line.strip_prefix("Name=") {
                let name = name.trim();
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

fn identity_from_parts(
    pid: u32,
    resource_class: &str,
    desktop_file: &str,
    caption: &str,
) -> AppIdentity {
    let process_name = proc_process_name(pid)
        .or_else(|| (!resource_class.trim().is_empty()).then(|| resource_class.trim().to_string()))
        .unwrap_or_default();
    let app_name = desktop_display_name(desktop_file)
        .or_else(|| {
            let class = resource_class.trim();
            (!class.is_empty()).then(|| class.to_string())
        })
        .unwrap_or_else(|| process_name.clone());
    let window_title = {
        let title = caption.trim();
        (!title.is_empty()).then(|| title.to_string())
    };
    AppIdentity {
        process_name,
        app_name,
        window_title,
    }
}

fn kwin_window_for_target(target: ActivationTarget) -> Option<kwin::KWinWindow> {
    let snapshot = kwin::snapshot()?;
    if target.window_handle != 0 {
        if let Some(window) = snapshot
            .windows
            .iter()
            .find(|window| hash_uuid(&window.uuid) == target.window_handle)
        {
            return Some(window.clone());
        }
    }
    snapshot
        .windows
        .iter()
        .find(|window| window.pid == target.process_id)
        .cloned()
}

fn wlr_window_for_target(target: ActivationTarget) -> Option<wlr::WlrWindow> {
    let snapshot = wlr::snapshot()?;
    snapshot
        .windows
        .into_iter()
        .find(|window| target.window_handle != 0 && window.handle == target.window_handle)
}

fn kwin_active_window() -> Option<(String, kwin::KWinWindow)> {
    let snapshot = kwin::snapshot()?;
    let active = snapshot.active.clone()?;
    snapshot
        .windows
        .iter()
        .find(|window| window.uuid == active)
        .cloned()
        .map(|window| (active, window))
}

pub(crate) fn activation_target() -> Option<ActivationTarget> {
    if let Some((uuid, window)) = kwin_active_window() {
        return Some(ActivationTarget {
            window_handle: hash_uuid(&uuid),
            process_id: window.pid,
            cursor_position: kwin::cursor_position(),
        });
    }
    if let Some(snapshot) = wlr::snapshot() {
        if let Some(window) = snapshot.active {
            return Some(ActivationTarget {
                window_handle: window.handle,
                process_id: 0,
                cursor_position: crate::linux_native::input::cursor_location(),
            });
        }
    }
    x11_activation_target()
}

pub(crate) fn app_identity(target: ActivationTarget) -> Option<AppIdentity> {
    if kwin::available() {
        if let Some(window) = kwin_window_for_target(target) {
            return Some(identity_from_parts(
                window.pid,
                &window.resource_class,
                &window.desktop_file,
                &window.caption,
            ));
        }
    }
    if let Some(window) = wlr_window_for_target(target) {
        return Some(identity_from_parts(
            0,
            &window.app_id,
            &window.app_id,
            &window.title,
        ));
    }
    x11_app_identity(target)
}

pub(crate) fn list_running_apps() -> Vec<AppIdentity> {
    if kwin::available() {
        if let Some(snapshot) = kwin::snapshot() {
            let mut seen = std::collections::HashSet::new();
            let mut apps = Vec::new();
            for window in snapshot.windows {
                if window.skip_taskbar {
                    continue;
                }
                let identity = identity_from_parts(
                    window.pid,
                    &window.resource_class,
                    &window.desktop_file,
                    &window.caption,
                );
                let key = if identity.process_name.is_empty() {
                    identity.app_name.to_lowercase()
                } else {
                    identity.process_name.to_lowercase()
                };
                if key.is_empty() || !seen.insert(key) {
                    continue;
                }
                apps.push(identity);
            }
            return apps;
        }
    }
    if let Some(snapshot) = wlr::snapshot() {
        let mut seen = std::collections::HashSet::new();
        let mut apps = Vec::new();
        for window in snapshot.windows {
            if window.minimized {
                continue;
            }
            let identity = identity_from_parts(0, &window.app_id, &window.app_id, &window.title);
            let key = if identity.process_name.is_empty() {
                identity.app_name.to_lowercase()
            } else {
                identity.process_name.to_lowercase()
            };
            if key.is_empty() || !seen.insert(key) {
                continue;
            }
            apps.push(identity);
        }
        return apps;
    }
    x11_list_running_apps()
}

pub(crate) fn activate_target(target: ActivationTarget) -> Result<(), String> {
    if kwin::available() {
        let snapshot = kwin::snapshot().ok_or_else(|| "无法读取 KWin 窗口列表".to_string())?;
        let window = snapshot
            .windows
            .iter()
            .find(|window| {
                hash_uuid(&window.uuid) == target.window_handle && window.pid == target.process_id
            })
            .ok_or_else(|| "原目标窗口已关闭".to_string())?;
        let uuid = window.uuid.clone();
        kwin::activate_window(&uuid)?;
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if let Some(snapshot) = kwin::snapshot() {
                if snapshot.active.as_deref() == Some(uuid.as_str()) {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        return Err("激活原目标窗口超时".into());
    }
    if wlr_window_for_target(target).is_some() {
        wlr::activate_window(target.window_handle)?;
        return Ok(());
    }
    x11_activate_target(target)
}

// ---------- X11 兜底（x11rb，纯 Rust） ----------

mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt as _, EventMask,
        Window,
    };

    fn intern(conn: &impl Connection, name: &str) -> Result<Atom, String> {
        conn.intern_atom(false, name.as_bytes())
            .map_err(|error| format!("X11 intern_atom 失败：{error}"))?
            .reply()
            .map(|reply| reply.atom)
            .map_err(|error| format!("X11 intern_atom 回复失败：{error}"))
    }

    fn root_window(conn: &impl Connection) -> Result<Window, String> {
        let screen = conn.setup().roots.first().ok_or("X11 没有可用屏幕")?;
        Ok(screen.root)
    }

    fn get_property(
        conn: &impl Connection,
        window: Window,
        property: Atom,
        type_: Atom,
    ) -> Result<Option<Vec<u8>>, String> {
        let reply = conn
            .get_property(false, window, property, type_, 0, u32::MAX)
            .map_err(|error| format!("X11 get_property 失败：{error}"))?
            .reply()
            .map_err(|error| format!("X11 get_property 回复失败：{error}"))?;
        if reply.value.is_empty() {
            Ok(None)
        } else {
            Ok(Some(reply.value))
        }
    }

    fn window_pid(conn: &impl Connection, window: Window, atom_pid: Atom) -> u32 {
        get_property(conn, window, atom_pid, AtomEnum::CARDINAL.into())
            .ok()
            .flatten()
            .and_then(|bytes| {
                bytes
                    .get(..4)
                    .map(|chunk| u32::from_ne_bytes(chunk.try_into().unwrap()))
            })
            .unwrap_or(0)
    }

    fn window_class(conn: &impl Connection, window: Window) -> Option<(String, String)> {
        let bytes = get_property(
            conn,
            window,
            AtomEnum::WM_CLASS.into(),
            AtomEnum::STRING.into(),
        )
        .ok()
        .flatten()?;
        let mut parts = bytes
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned());
        let instance = parts.next().unwrap_or_default();
        let class = parts.next().unwrap_or_default();
        Some((instance, class))
    }

    fn window_title(
        conn: &impl Connection,
        window: Window,
        atom_net_wm_name: Atom,
        atom_utf8_string: Atom,
    ) -> Option<String> {
        if let Ok(Some(bytes)) = get_property(conn, window, atom_net_wm_name, atom_utf8_string) {
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        get_property(
            conn,
            window,
            AtomEnum::WM_NAME.into(),
            AtomEnum::STRING.into(),
        )
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(super) fn activation_target() -> Option<ActivationTarget> {
        let (conn, _) = x11rb::connect(None).ok()?;
        let root = root_window(&conn).ok()?;
        let atom_active = intern(&conn, "_NET_ACTIVE_WINDOW").ok()?;
        let atom_pid = intern(&conn, "_NET_WM_PID").ok()?;
        let active = get_property(&conn, root, atom_active, AtomEnum::WINDOW.into())
            .ok()
            .flatten()
            .and_then(|bytes| {
                bytes
                    .get(..4)
                    .map(|chunk| u32::from_ne_bytes(chunk.try_into().unwrap()))
            })
            .filter(|window| *window != 0)?;
        let pid = window_pid(&conn, active, atom_pid);
        let pointer = conn.query_pointer(root).ok()?.reply().ok()?;
        Some(ActivationTarget {
            window_handle: active as isize,
            process_id: pid,
            cursor_position: Some((pointer.root_x as i32, pointer.root_y as i32)),
        })
    }

    pub(super) fn app_identity(target: ActivationTarget) -> Option<AppIdentity> {
        let (conn, _) = x11rb::connect(None).ok()?;
        let window = target.window_handle as u32;
        if window == 0 {
            return None;
        }
        let atom_pid = intern(&conn, "_NET_WM_PID").ok()?;
        let atom_net_wm_name = intern(&conn, "_NET_WM_NAME").ok()?;
        let atom_utf8_string = intern(&conn, "UTF8_STRING").ok()?;
        let pid = window_pid(&conn, window, atom_pid);
        let (instance, class) = window_class(&conn, window).unwrap_or_default();
        let title =
            window_title(&conn, window, atom_net_wm_name, atom_utf8_string).unwrap_or_default();
        let resource_class = if !class.is_empty() { class } else { instance };
        Some(identity_from_parts(pid, &resource_class, "", &title))
    }

    pub(super) fn list_running_apps() -> Vec<AppIdentity> {
        let Ok((conn, _)) = x11rb::connect(None) else {
            return Vec::new();
        };
        let Ok(root) = root_window(&conn) else {
            return Vec::new();
        };
        let Ok(atom_client_list) = intern(&conn, "_NET_CLIENT_LIST") else {
            return Vec::new();
        };
        let Ok(atom_pid) = intern(&conn, "_NET_WM_PID") else {
            return Vec::new();
        };
        let Ok(atom_net_wm_name) = intern(&conn, "_NET_WM_NAME") else {
            return Vec::new();
        };
        let Ok(atom_utf8_string) = intern(&conn, "UTF8_STRING") else {
            return Vec::new();
        };
        let Some(bytes) = get_property(&conn, root, atom_client_list, AtomEnum::WINDOW.into())
            .ok()
            .flatten()
        else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        let mut apps = Vec::new();
        for window in bytes
            .chunks_exact(4)
            .filter_map(|chunk| u32::from_ne_bytes(chunk.try_into().unwrap()).checked_sub(0))
        {
            let pid = window_pid(&conn, window, atom_pid);
            if pid == 0 {
                continue;
            }
            let (instance, class) = window_class(&conn, window).unwrap_or_default();
            let title =
                window_title(&conn, window, atom_net_wm_name, atom_utf8_string).unwrap_or_default();
            let resource_class = if !class.is_empty() { class } else { instance };
            let identity = identity_from_parts(pid, &resource_class, "", &title);
            let key = if identity.process_name.is_empty() {
                identity.app_name.to_lowercase()
            } else {
                identity.process_name.to_lowercase()
            };
            if key.is_empty() || !seen.insert(key) {
                continue;
            }
            apps.push(identity);
        }
        apps
    }

    pub(super) fn activate_target(target: ActivationTarget) -> Result<(), String> {
        let (conn, _) = x11rb::connect(None).map_err(|error| format!("连接 X11 失败：{error}"))?;
        let root = root_window(&conn)?;
        let window = target.window_handle as u32;
        if window == 0 {
            return Err("原目标窗口无效".into());
        }
        let atom_active =
            intern(&conn, "_NET_ACTIVE_WINDOW").map_err(|error| format!("{error}"))?;
        let data = ClientMessageData::from([1u32, 0, 0, 0, 0]);
        let event = ClientMessageEvent::new(32, window, atom_active, data);
        conn.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )
        .map_err(|error| format!("发送激活窗口事件失败：{error}"))?;
        conn.flush()
            .map_err(|error| format!("刷新 X11 连接失败：{error}"))?;
        Ok(())
    }
}

fn x11_activation_target() -> Option<ActivationTarget> {
    x11::activation_target()
}

fn x11_app_identity(target: ActivationTarget) -> Option<AppIdentity> {
    x11::app_identity(target)
}

fn x11_list_running_apps() -> Vec<AppIdentity> {
    x11::list_running_apps()
}

fn x11_activate_target(target: ActivationTarget) -> Result<(), String> {
    x11::activate_target(target)
}
