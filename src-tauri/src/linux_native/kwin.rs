//! KDE Wayland 原生桥接：
//! - KWin 脚本把活动窗口、窗口列表与指针位置推给本进程的 D-Bus 服务（`com.henjicc.sayit.KWinBridge`）
//! - 通过 KWin Scripting D-Bus 加载一次性脚本激活指定窗口
//! - 通过 KWin ScreenShot2 D-Bus（org.kde.KWin.ScreenShot2）截取指定窗口的原始像素

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use zbus::blocking::Connection;
use zbus::zvariant::{DynamicTuple, Fd, OwnedValue, Value};

const KWIN_SERVICE: &str = "org.kde.KWin";
const SCRIPTING_PATH: &str = "/Scripting";
const SCRIPTING_IFACE: &str = "org.kde.kwin.Scripting";
const SCRIPT_IFACE: &str = "org.kde.kwin.Script";
const SCREENSHOT_PATH: &str = "/org/kde/KWin/ScreenShot2";
const SCREENSHOT_IFACE: &str = "org.kde.KWin.ScreenShot2";

const BRIDGE_SERVICE: &str = "com.henjicc.sayit.KWinBridge";
const BRIDGE_PATH: &str = "/KWinBridge";
const BRIDGE_PLUGIN: &str = "sayit-bridge";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KWinWindow {
    pub(crate) uuid: String,
    pub(crate) pid: u32,
    #[serde(default)]
    pub(crate) resource_class: String,
    #[serde(default)]
    pub(crate) caption: String,
    #[serde(default)]
    pub(crate) desktop_file: String,
    #[serde(default)]
    pub(crate) skip_taskbar: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KWinSnapshot {
    #[serde(default)]
    pub(crate) active: Option<String>,
    #[serde(default)]
    pub(crate) windows: Vec<KWinWindow>,
}

#[derive(Default)]
struct State {
    snapshot: KWinSnapshot,
    has_snapshot: bool,
    cursor: Option<(i32, i32)>,
    work_area: Option<(i32, i32, i32, i32)>,
}

impl State {
    const fn empty() -> Self {
        Self {
            snapshot: KWinSnapshot {
                active: None,
                windows: Vec::new(),
            },
            has_snapshot: false,
            cursor: None,
            work_area: None,
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State::empty());
static READY: Condvar = Condvar::new();
static CONNECTION: OnceLock<Connection> = OnceLock::new();
static SCRIPT_PATH: OnceLock<PathBuf> = OnceLock::new();
static SCRIPT_CALL_LOCK: Mutex<()> = Mutex::new(());
static PLUGIN_SEQ: AtomicU64 = AtomicU64::new(1);

struct KWinBridge;

#[zbus::interface(name = "com.henjicc.sayit.KWinBridge")]
impl KWinBridge {
    fn windows(&self, payload: &str) {
        let Ok(snapshot) = serde_json::from_str::<KWinSnapshot>(payload) else {
            return;
        };
        if let Ok(mut state) = STATE.lock() {
            state.snapshot = snapshot;
            state.has_snapshot = true;
            READY.notify_all();
        }
    }

    fn cursor(&self, x: i32, y: i32) {
        if let Ok(mut state) = STATE.lock() {
            state.cursor = Some((x, y));
        }
    }

    fn work_area(&self, x: i32, y: i32, width: i32, height: i32) {
        if let Ok(mut state) = STATE.lock() {
            if width > 0 && height > 0 {
                state.work_area = Some((x, y, width, height));
            }
        }
    }
}

const BRIDGE_SCRIPT: &str = r#"
function sayitReport() {
  var ws = workspace.windowList();
  var a = workspace.activeWindow;
  var out = { active: a ? String(a.internalId) : null, windows: [] };
  for (var i = 0; i < ws.length; i++) {
    var w = ws[i];
    if (!w.normalWindow) continue;
    out.windows.push({
      uuid: String(w.internalId),
      pid: w.pid,
      resourceClass: w.resourceClass,
      caption: w.caption,
      desktopFile: w.desktopFileName,
      skipTaskbar: w.skipTaskbar
    });
  }
  callDBus('com.henjicc.sayit.KWinBridge', '/KWinBridge', 'com.henjicc.sayit.KWinBridge', 'Windows', JSON.stringify(out));
  sayitWorkAreaPush();
}
function sayitWorkAreaPush() {
  try {
    var wa = workspace.clientArea(KWin.WorkArea, workspace.activeScreen, workspace.currentDesktop);
    if (wa) {
      callDBus('com.henjicc.sayit.KWinBridge', '/KWinBridge', 'com.henjicc.sayit.KWinBridge', 'WorkArea', Math.round(wa.x), Math.round(wa.y), Math.round(wa.width), Math.round(wa.height));
    }
  } catch (e) {}
}
function sayitCursorPush() {
  var p = workspace.cursorPos;
  callDBus('com.henjicc.sayit.KWinBridge', '/KWinBridge', 'com.henjicc.sayit.KWinBridge', 'Cursor', p.x, p.y);
}
sayitReport();
sayitCursorPush();
workspace.windowActivated.connect(sayitReport);
workspace.windowAdded.connect(sayitReport);
workspace.windowRemoved.connect(sayitReport);
var sayitPoll = new QTimer();
sayitPoll.interval = 1500;
sayitPoll.timeout.connect(sayitReport);
sayitPoll.start();
// 指针位置由 cursorPosChanged 信号驱动，不轮询：40ms 轮询会在移动鼠标时持续产生 D-Bus 往返。
workspace.cursorPosChanged.connect(sayitCursorPush);
"#;

fn is_kde_wayland() -> bool {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let session_desktop = std::env::var("XDG_SESSION_DESKTOP").unwrap_or_default();
    let full_session = std::env::var("KDE_FULL_SESSION").unwrap_or_default();
    wayland
        && (desktop.to_ascii_uppercase().contains("KDE")
            || session_desktop.to_ascii_uppercase().contains("KDE")
            || full_session.eq_ignore_ascii_case("true"))
}

fn connection() -> Result<&'static Connection, String> {
    CONNECTION
        .get()
        .ok_or_else(|| "KWin 桥接服务尚未启动".to_string())
}

pub(crate) fn start() -> Result<(), String> {
    if !is_kde_wayland() {
        return Ok(());
    }
    if CONNECTION.get().is_none() {
        let connection = zbus::blocking::connection::Builder::session()
            .map_err(|e| format!("连接会话总线失败：{e}"))?
            .name(BRIDGE_SERVICE)
            .map_err(|e| format!("注册 KWin 桥接服务名失败：{e}"))?
            // 已有实例（或调试探针）持有该名字时不能抢占：抢走后对方的窗口/光标数据就断了。
            .replace_existing_names(false)
            .serve_at(BRIDGE_PATH, KWinBridge)
            .map_err(|e| format!("导出 KWin 桥接对象失败：{e}"))?
            .build()
            .map_err(|e| format!("建立 KWin 桥接连接失败：{e}"))?;
        let _ = CONNECTION.set(connection);
    }
    let conn = connection()?;
    let path = std::env::temp_dir().join(format!("sayit-kwin-bridge-{}.js", std::process::id()));
    let _ = fs::write(&path, BRIDGE_SCRIPT);
    let _ = SCRIPT_PATH.set(path.clone());
    let _guard = SCRIPT_CALL_LOCK
        .lock()
        .map_err(|_| "KWin 脚本锁失败".to_string())?;
    let _ = unload_script(conn, BRIDGE_PLUGIN);
    let path_str = path.to_string_lossy().to_string();
    let id = load_script(conn, &path_str, BRIDGE_PLUGIN)?;
    run_script(conn, id)?;
    drop(_guard);
    // 等初始窗口快照到达（KWin 执行脚本后立即 callDBus）。
    let deadline = Instant::now() + Duration::from_millis(600);
    let mut state = STATE.lock().map_err(|_| "KWin 状态锁失败".to_string())?;
    while !state.has_snapshot {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (guard, _) = READY
            .wait_timeout(state, remaining)
            .map_err(|_| "KWin 状态锁失败".to_string())?;
        state = guard;
    }
    Ok(())
}

pub(crate) fn shutdown() {
    if let Ok(conn) = connection() {
        let _guard = SCRIPT_CALL_LOCK.lock();
        let _ = unload_script(conn, BRIDGE_PLUGIN);
    }
    if let Some(path) = SCRIPT_PATH.get() {
        let _ = fs::remove_file(path);
    }
}

pub(crate) fn available() -> bool {
    is_kde_wayland() && CONNECTION.get().is_some()
}

pub(crate) fn snapshot() -> Option<KWinSnapshot> {
    if !is_kde_wayland() {
        return None;
    }
    let ok = {
        let mut state = STATE.lock().ok()?;
        if !state.has_snapshot {
            let deadline = Instant::now() + Duration::from_millis(400);
            while !state.has_snapshot {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let (guard, _) = READY.wait_timeout(state, remaining).ok()?;
                state = guard;
            }
        }
        state.has_snapshot
    };
    if !ok {
        return None;
    }
    STATE.lock().ok().map(|state| state.snapshot.clone())
}

pub(crate) fn cursor_position() -> Option<(i32, i32)> {
    if !is_kde_wayland() {
        return None;
    }
    let mut state = STATE.lock().ok()?;
    if state.cursor.is_none() && !state.has_snapshot {
        let deadline = Instant::now() + Duration::from_millis(300);
        while state.cursor.is_none() && !state.has_snapshot {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (guard, _) = READY.wait_timeout(state, remaining).ok()?;
            state = guard;
        }
    }
    state.cursor
}

pub(crate) fn work_area() -> Option<(i32, i32, i32, i32)> {
    if !is_kde_wayland() {
        return None;
    }
    let mut state = STATE.lock().ok()?;
    if state.work_area.is_none() && !state.has_snapshot {
        let deadline = Instant::now() + Duration::from_millis(400);
        while state.work_area.is_none() && !state.has_snapshot {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (guard, _) = READY.wait_timeout(state, remaining).ok()?;
            state = guard;
        }
    }
    state.work_area
}

fn load_script(conn: &Connection, path: &str, plugin: &str) -> Result<i32, String> {
    let reply = conn
        .call_method(
            Some(KWIN_SERVICE),
            SCRIPTING_PATH,
            Some(SCRIPTING_IFACE),
            "loadScript",
            &DynamicTuple((path, plugin)),
        )
        .map_err(|error| format!("KWin 加载脚本失败：{error}"))?;
    reply
        .body()
        .deserialize::<i32>()
        .map_err(|error| format!("解析 KWin 脚本 id 失败：{error}"))
}

fn run_script(conn: &Connection, id: i32) -> Result<(), String> {
    let path = format!("/Scripting/Script{id}");
    conn.call_method(
        Some(KWIN_SERVICE),
        path.as_str(),
        Some(SCRIPT_IFACE),
        "run",
        &DynamicTuple(()),
    )
    .map_err(|error| format!("运行 KWin 脚本失败：{error}"))?;
    Ok(())
}

fn unload_script(conn: &Connection, plugin: &str) -> Result<bool, String> {
    let reply = conn
        .call_method(
            Some(KWIN_SERVICE),
            SCRIPTING_PATH,
            Some(SCRIPTING_IFACE),
            "unloadScript",
            &DynamicTuple((plugin,)),
        )
        .map_err(|error| format!("卸载 KWin 脚本失败：{error}"))?;
    reply
        .body()
        .deserialize::<bool>()
        .map_err(|error| format!("解析卸载结果失败：{error}"))
}

/// 通过 KWin 一次性脚本激活指定 uuid 的窗口。
pub(crate) fn activate_window(uuid: &str) -> Result<(), String> {
    if !is_kde_wayland() {
        return Err("当前不是 KDE Wayland 会话".into());
    }
    if CONNECTION.get().is_none() {
        start()?;
    }
    let conn = connection()?;
    let literal = serde_json::to_string(uuid).map_err(|e| e.to_string())?;
    let script = format!(
        "var target = {literal};\n\
         var ws = workspace.windowList();\n\
         for (var i = 0; i < ws.length; i++) {{\n\
           if (String(ws[i].internalId) === target) {{ workspace.activeWindow = ws[i]; break; }}\n\
         }}\n"
    );
    let seq = PLUGIN_SEQ.fetch_add(1, Ordering::Relaxed);
    let plugin = format!("sayit-activate-{}-{seq}", std::process::id());
    let path = std::env::temp_dir().join(format!("{plugin}.js"));
    fs::write(&path, script).map_err(|error| format!("写入 KWin 激活脚本失败：{error}"))?;
    let result = (|| {
        let _guard = SCRIPT_CALL_LOCK
            .lock()
            .map_err(|_| "KWin 脚本锁失败".to_string())?;
        let _ = unload_script(conn, &plugin);
        let id = load_script(conn, &path.to_string_lossy(), &plugin)?;
        run_script(conn, id)
    })();
    let _ = fs::remove_file(&path);
    if let Ok(conn) = connection() {
        let _guard = SCRIPT_CALL_LOCK.lock();
        let _ = unload_script(conn, &plugin);
    }
    result
}

pub(crate) struct CapturedWindow {
    pub(crate) image: image::RgbaImage,
}

/// 通过 KWin ScreenShot2 截取指定 uuid 窗口的客户区（原生 KDE Wayland 接口，无需录屏授权弹窗）。
pub(crate) fn capture_window(
    uuid: &str,
    include_cursor: bool,
    max_side: u32,
) -> Result<CapturedWindow, String> {
    if !is_kde_wayland() {
        return Err("当前不是 KDE Wayland 会话".into());
    }
    if CONNECTION.get().is_none() {
        start()?;
    }
    let conn = connection()?;
    let (reader, writer) =
        UnixStream::pair().map_err(|error| format!("创建截图通信用管道失败：{error}"))?;
    let read_thread = std::thread::Builder::new()
        .name("kwin-screenshot-read".into())
        .spawn(move || {
            let mut reader = reader;
            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            bytes
        })
        .map_err(|error| format!("启动截图读取线程失败：{error}"))?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("include-shadow", Value::from(false));
    options.insert("include-decoration", Value::from(false));
    options.insert("include-cursor", Value::from(include_cursor));
    options.insert("native-resolution", Value::from(true));
    let fd = Fd::from(&writer);
    let reply = conn
        .call_method(
            Some(KWIN_SERVICE),
            SCREENSHOT_PATH,
            Some(SCREENSHOT_IFACE),
            "CaptureWindow",
            &DynamicTuple((uuid, options, fd)),
        )
        .map_err(|error| format!("KWin 窗口截图失败：{error}"));
    drop(writer);
    let bytes = read_thread
        .join()
        .map_err(|_| "截图读取线程崩溃".to_string())?;
    let reply = reply?;
    let results: HashMap<String, OwnedValue> = reply
        .body()
        .deserialize()
        .map_err(|error| format!("解析 KWin 截图结果失败：{error}"))?;
    let width = results
        .get("width")
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| "KWin 截图结果缺少宽度".to_string())?;
    let height = results
        .get("height")
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| "KWin 截图结果缺少高度".to_string())?;
    let stride = results
        .get("stride")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(width * 4) as usize;
    let format = results
        .get("format")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(4);
    let image = decode_qimage(&bytes, width, height, stride, format)?;
    let image = downscale_if_needed(image, max_side);
    Ok(CapturedWindow { image })
}

fn decode_qimage(
    bytes: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    format: u32,
) -> Result<image::RgbaImage, String> {
    let row_bytes = width as usize * 4;
    if bytes.len() < stride.saturating_mul(height as usize) || stride < row_bytes {
        return Err(format!(
            "KWin 截图数据大小不符：{} 字节，期望至少 {}（{width}x{height}, stride={stride}）",
            bytes.len(),
            stride * height as usize
        ));
    }
    // QImage::Format: 4 = RGB32 (0xffRRGGBB), 5 = ARGB32, 6 = ARGB32_Premultiplied。
    // 内存里都是 B,G,R,A（小端），区别只在 alpha 语义。
    let premultiplied = format == 6;
    let mut rgba = Vec::with_capacity(row_bytes * height as usize);
    for y in 0..height as usize {
        let row = &bytes[y * stride..y * stride + row_bytes];
        for pixel in row.chunks_exact(4) {
            let (b, g, r, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
            let alpha = if format == 4 { 255 } else { a };
            let (r, g, b) = if premultiplied && alpha > 0 && alpha < 255 {
                (
                    ((r as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8,
                    ((g as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8,
                    ((b as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8,
                )
            } else {
                (r, g, b)
            };
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| "构造截图图像失败".to_string())
}

fn downscale_if_needed(image: image::RgbaImage, max_side: u32) -> image::RgbaImage {
    if max_side == 0 {
        return image;
    }
    let (width, height) = image.dimensions();
    let long_side = width.max(height);
    if long_side <= max_side {
        return image;
    }
    let scale = max_side as f64 / long_side as f64;
    let new_width = (width as f64 * scale).round().max(1.0) as u32;
    let new_height = (height as f64 * scale).round().max(1.0) as u32;
    image::imageops::resize(
        &image,
        new_width,
        new_height,
        image::imageops::FilterType::Triangle,
    )
}
