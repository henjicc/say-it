//! wlroots / Sway / Hyprland 等合成器的通用窗口回退：
//! 通过 `zwlr_foreign_toplevel_management_unstable_v1` 读取活动窗口、标题与 app_id，并可激活窗口。
//! 每次调用建立短连接带一次 roundtrip，避免常驻线程和协议对象生命周期管理。
//! GNOME/Mutter 不实现该协议，会自然回退到 X11/基线。

use std::collections::HashMap;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self, ZwlrForeignToplevelManagerV1,
};

#[derive(Clone, Debug)]
pub(crate) struct WlrWindow {
    pub(crate) handle: isize,
    pub(crate) app_id: String,
    pub(crate) title: String,
    pub(crate) minimized: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub(crate) active: Option<WlrWindow>,
    pub(crate) windows: Vec<WlrWindow>,
}

#[derive(Default)]
struct WindowState {
    app_id: String,
    title: String,
    activated: bool,
    minimized: bool,
}

#[derive(Default)]
struct State {
    windows: HashMap<u32, WindowState>,
    handles: HashMap<u32, ZwlrForeignToplevelHandleV1>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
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

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_seat::WlSeat,
        _event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let id = toplevel.id().protocol_id();
            state.windows.entry(id).or_default();
            state.handles.insert(id, toplevel);
        }
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        match event {
            zwlr_foreign_toplevel_handle_v1::Event::Title { title } => {
                state.windows.entry(id).or_default().title = title;
            }
            zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                state.windows.entry(id).or_default().app_id = app_id;
            }
            zwlr_foreign_toplevel_handle_v1::Event::State { state: flags } => {
                let window = state.windows.entry(id).or_default();
                let has = |value: u8| flags.iter().any(|byte| *byte == value);
                // 协议枚举：0=maximized, 1=minimized, 2=activated, 3=fullscreen。
                window.minimized = has(1);
                window.activated = has(2);
            }
            zwlr_foreign_toplevel_handle_v1::Event::Closed => {
                state.windows.remove(&id);
                state.handles.remove(&id);
            }
            _ => {}
        }
    }
}

fn fnv_handle(app_id: &str, title: &str) -> isize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in app_id.as_bytes().iter().chain(b"\0").chain(title.as_bytes()) {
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

fn connect() -> Option<(Connection, State, wl_seat::WlSeat)> {
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
    let qh = queue.handle();
    let _manager = globals
        .bind::<ZwlrForeignToplevelManagerV1, State, _>(&qh, 1..=3, ())
        .ok()?;
    let seat = globals
        .bind::<wl_seat::WlSeat, State, _>(&qh, 1..=7, ())
        .ok()?;
    let mut state = State::default();
    // 第一次 roundtrip 拿到 manager/toplevel 对象创建事件，第二次拿到各窗口初始属性。
    queue.roundtrip(&mut state).ok()?;
    queue.roundtrip(&mut state).ok()?;
    Some((conn, state, seat))
}

fn snapshot_from(state: &State) -> Snapshot {
    let mut windows: Vec<WlrWindow> = state
        .windows
        .iter()
        .map(|(_id, window)| WlrWindow {
            handle: fnv_handle(&window.app_id, &window.title),
            app_id: window.app_id.clone(),
            title: window.title.clone(),
            minimized: window.minimized,
        })
        .collect();
    windows.sort_by_key(|window| window.handle);
    let active = state
        .windows
        .values()
        .find(|window| window.activated)
        .map(|window| WlrWindow {
            handle: fnv_handle(&window.app_id, &window.title),
            app_id: window.app_id.clone(),
            title: window.title.clone(),
            minimized: window.minimized,
        });
    Snapshot { active, windows }
}

pub(crate) fn snapshot() -> Option<Snapshot> {
    connect().map(|(_conn, state, _seat)| snapshot_from(&state))
}

pub(crate) fn activate_window(handle: isize) -> Result<(), String> {
    let (conn, state, seat) =
        connect().ok_or_else(|| "当前合成器不支持 wlr-foreign-toplevel".to_string())?;
    let target = state
        .windows
        .iter()
        .find(|(_id, window)| fnv_handle(&window.app_id, &window.title) == handle)
        .map(|(id, _)| *id)
        .ok_or_else(|| "原目标窗口已关闭".to_string())?;
    let toplevel = state
        .handles
        .get(&target)
        .ok_or_else(|| "无法定位原目标窗口".to_string())?;
    toplevel.activate(&seat);
    conn.flush().map_err(|error| format!("激活窗口失败：{error}"))?;
    Ok(())
}
