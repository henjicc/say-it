use nsh_core::prelude::*;

pub mod identity;
pub const ID: &str = identity::PRODUCT_ID;
pub mod application;
#[path = "../../src-tauri/src/atomic_file.rs"]
pub(crate) mod atomic_file;
#[cfg(any(windows, target_os = "macos"))]
mod comparison;
#[cfg(any(windows, target_os = "macos"))]
mod cues;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use std::eprintln as dlog;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/cancellation.rs"]
pub mod cancellation;
#[cfg(any(windows, target_os = "macos"))]
pub mod engine;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/desktop/system_mute.rs"]
mod system_mute;
#[cfg(windows)]
#[path = "../../src-tauri/src/windows_native.rs"]
mod windows_native;
#[cfg(target_os = "macos")]
#[path = "../../src-tauri/src/macos_native.rs"]
mod macos_native;
#[cfg(any(windows, target_os = "macos"))]
mod overlay_host;

#[cfg(any(windows, target_os = "macos"))]
mod about;
#[cfg(any(windows, target_os = "macos"))]
mod answer;
#[cfg(any(windows, target_os = "macos"))]
mod indicator;
#[cfg(any(windows, target_os = "macos"))]
mod orb;
#[cfg(any(windows, target_os = "macos"))]
mod recorder_overlay;
#[cfg(any(windows, target_os = "macos"))]
mod subtitle_overlay;
#[cfg(any(windows, target_os = "macos"))]
mod audio_dsp;
#[cfg(any(windows, target_os = "macos"))]
mod benchmark;
#[cfg(any(windows, target_os = "macos"))]
mod broadcast;
#[cfg(windows)]
mod win_hotkey;
#[cfg(any(windows, target_os = "macos"))]
mod context;
#[cfg(any(windows, target_os = "macos"))]
mod context_panel;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/learning/correction.rs"]
mod correction;
#[cfg(any(windows, target_os = "macos"))]
mod demo;
#[cfg(any(windows, target_os = "macos"))]
mod developer;
#[cfg(any(windows, target_os = "macos"))]
mod formal_migration;
#[cfg(any(windows, target_os = "macos"))]
mod history;
#[cfg(any(windows, target_os = "macos"))]
mod history_db;
pub mod i18n;
#[cfg(windows)]
mod ime_candidate;
#[cfg(windows)]
mod ime_panel;
#[cfg(any(windows, target_os = "macos"))]
mod intent_panel;
#[cfg(any(windows, target_os = "macos"))]
mod interpret;
#[cfg(any(windows, target_os = "macos"))]
mod lab;
#[cfg(any(windows, target_os = "macos"))]
mod lexicon_panel;
#[cfg(any(windows, target_os = "macos"))]
mod mcp;
#[cfg(any(windows, target_os = "ios", target_os = "android"))]
mod mobile;
#[cfg(any(windows, target_os = "macos"))]
mod model_list;
#[cfg(any(windows, target_os = "macos"))]
mod model_sources;
#[cfg(windows)]
#[path = "../../src-tauri/src/desktop/native_win/platform.rs"]
mod native_win;
#[cfg(any(windows, target_os = "macos"))]
mod onboarding;
#[cfg(any(windows, target_os = "macos"))]
mod packs;
#[cfg(any(windows, target_os = "macos"))]
mod panels;
#[cfg(any(windows, target_os = "macos"))]
mod picker;
#[cfg(any(windows, target_os = "macos"))]
mod plugins;
#[cfg(any(windows, target_os = "macos"))]
mod polish;
#[cfg(any(windows, target_os = "macos"))]
mod polish_panel;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/process_name.rs"]
mod process;
#[cfg(any(windows, target_os = "macos"))]
mod profile_panel;
#[cfg(any(windows, target_os = "macos"))]
mod provider;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/scene_apps.rs"]
mod scene_apps;
#[cfg(any(windows, target_os = "macos"))]
mod scene_settings;
#[cfg(any(windows, target_os = "macos"))]
mod scenes;
#[cfg(any(windows, target_os = "macos"))]
mod search;
#[cfg(any(windows, target_os = "macos"))]
mod services;
mod settings;
#[cfg(any(windows, target_os = "macos"))]
mod settings_ext;
#[cfg(any(windows, target_os = "macos"))]
mod shortcuts;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../../src-tauri/src/application/smart_prompt.rs"]
mod smart_prompt;
#[cfg(any(windows, target_os = "macos"))]
mod snippet_panel;
pub mod snippets;
#[cfg(any(windows, target_os = "macos"))]
mod startup;
#[cfg(any(windows, target_os = "macos"))]
mod state;
#[cfg(windows)]
mod texture;
mod widgets;

#[cfg(any(windows, target_os = "macos"))]
mod rule_panel;
mod rules;
#[cfg(any(windows, target_os = "macos"))]
mod script;
#[cfg(any(windows, target_os = "macos"))]
mod template_panel;
#[cfg(any(windows, target_os = "macos"))]
mod templates;
#[cfg(any(windows, target_os = "macos"))]
mod timeline;
#[cfg(any(windows, target_os = "macos"))]
mod transcript;
#[cfg(any(windows, target_os = "macos"))]
mod workspace;
#[cfg(any(windows, target_os = "macos"))]
use application::Layout;
use application::Page;
#[cfg(any(windows, target_os = "macos"))]
use nsh_core::{
    desktop::{QuitMode, WindowAttributes},
    element::desktop as desk,
};
#[cfg(any(windows, target_os = "macos"))]
use state::{Activity, Studio};
use widgets::*;

/// 按当前显示器可用工作区的逻辑尺寸计算首次打开的舒适窗口大小（与主分支 `desktop/window.rs` 一致）。
pub fn compute_initial_main_window_size(
    work_width_logical: f64,
    work_height_logical: f64,
) -> (f32, f32) {
    const MAIN_MIN_W: f64 = 400.0;
    const MAIN_MIN_H: f64 = 360.0;
    const PREF_MIN_W: f64 = 920.0;
    const PREF_MAX_W: f64 = 1120.0;
    const PREF_MIN_H: f64 = 620.0;
    const PREF_MAX_H: f64 = 760.0;
    const MARGIN: f64 = 48.0;
    let max_w = (work_width_logical - MARGIN).max(MAIN_MIN_W);
    let max_h = (work_height_logical - MARGIN).max(MAIN_MIN_H);
    let w = (work_width_logical * 0.72)
        .clamp(PREF_MIN_W, PREF_MAX_W)
        .min(max_w)
        .max(MAIN_MIN_W)
        .round() as f32;
    let h = (work_height_logical * 0.78)
        .clamp(PREF_MIN_H, PREF_MAX_H)
        .min(max_h)
        .max(MAIN_MIN_H)
        .round() as f32;
    (w, h)
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_default_size() -> Size<Points> {
    if let Some(d) = desk::displays().into_iter().find(|d| d.primary) {
        let work_w = d.visible_bounds.size.width.0 as f64;
        let work_h = d.visible_bounds.size.height.0 as f64;
        if work_w > 0.0 && work_h > 0.0 {
            let (w, h) = compute_initial_main_window_size(work_w, work_h);
            return size(px(w), px(h));
        }
    }
    size(px(1060.), px(720.))
}

#[cfg(target_os = "macos")]
const LEGACY_WEBVIEW_MACOS_SOCKET_NAME: &str = "com_henjicc_sayit_si.sock";

#[cfg(target_os = "macos")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct LegacyBridgeLaunch {
    args: Vec<String>,
    cwd: String,
}

#[cfg(target_os = "macos")]
struct LegacyBridgeSocket {
    path: std::path::PathBuf,
    dev: u64,
    ino: u64,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyBridgeBindError {
    AlreadyActive,
    Io(String),
}

#[cfg(target_os = "macos")]
static MACOS_INSTANCE_LOCK: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);

#[cfg(target_os = "macos")]
static MACOS_LEGACY_BRIDGE_SOCKET: std::sync::Mutex<Option<LegacyBridgeSocket>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "macos")]
static MACOS_LEGACY_BRIDGE_CHANNEL: std::sync::OnceLock<(
    tokio::sync::mpsc::UnboundedSender<LegacyBridgeLaunch>,
    std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<LegacyBridgeLaunch>>>,
)> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
fn legacy_bridge_channel() -> &'static (
    tokio::sync::mpsc::UnboundedSender<LegacyBridgeLaunch>,
    std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<LegacyBridgeLaunch>>>,
) {
    MACOS_LEGACY_BRIDGE_CHANNEL.get_or_init(|| {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (tx, std::sync::Mutex::new(Some(rx)))
    })
}

#[cfg(target_os = "macos")]
fn macos_instance_lock_dir() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .map(|home| {
            home.join("Library")
                .join("Application Support")
                .join(identity::PRODUCT_ID)
        })
        .unwrap_or_else(|| std::env::temp_dir().join(identity::PRODUCT_ID))
}

#[cfg(target_os = "macos")]
fn acquire_macos_instance_lock_in(
    dir: &std::path::Path,
    slot: &std::sync::Mutex<Option<std::fs::File>>,
) -> Result<(), ()> {
    use fs2::FileExt;
    let mut guard = match slot.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.is_some() {
        return Ok(());
    }
    if let Err(err) = std::fs::create_dir_all(dir) {
        dlog!(
            "[single-instance] create lock dir {} failed: {err}",
            dir.display()
        );
        return Ok(());
    }
    let path = dir.join(".sayit-instance.lock");
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(err) => {
            dlog!(
                "[single-instance] open lock file {} failed: {err}",
                path.display()
            );
            return Ok(());
        }
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            *guard = Some(file);
            Ok(())
        }
        Err(err)
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
        {
            Err(())
        }
        Err(err) => {
            dlog!(
                "[single-instance] lock {} failed unexpectedly: {err}",
                path.display()
            );
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
fn release_macos_instance_lock_from(slot: &std::sync::Mutex<Option<std::fs::File>>) {
    let file = match slot.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(file) = file {
        let _ = file.unlock();
        drop(file);
    }
}

#[cfg(any(target_os = "macos", all(test, any(windows, target_os = "macos"))))]
fn parse_legacy_bridge_payload(bytes: &[u8]) -> Option<(Vec<String>, String)> {
    // 单字节 0xFF 为只读存活探测载荷，不拉起当前原生窗口。
    if bytes == [0xFF] {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let (cwd, raw_args) = text.split_once("\0\0").unwrap_or(("", text));
    let args: Vec<String> = raw_args
        .split('\0')
        .skip(1)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Some((args, cwd.to_owned()))
}

#[cfg(target_os = "macos")]
fn bind_macos_legacy_bridge_socket_in<F>(
    dir: &std::path::Path,
    slot: &std::sync::Mutex<Option<LegacyBridgeSocket>>,
    on_launch: F,
) -> Result<(), LegacyBridgeBindError>
where
    F: Fn(LegacyBridgeLaunch) + Send + 'static,
{
    use std::io::{Read, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Duration;

    let mut guard = match slot.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.is_some() {
        return Ok(());
    }
    let current_uid = unsafe { libc::geteuid() };
    let path = dir.join(LEGACY_WEBVIEW_MACOS_SOCKET_NAME);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(LegacyBridgeBindError::Io(format!(
                "refusing to replace symlink at {}",
                path.display()
            )));
        }
        if meta.uid() != current_uid {
            return Err(LegacyBridgeBindError::Io(format!(
                "refusing to touch socket {} owned by uid {} (current uid {})",
                path.display(),
                meta.uid(),
                current_uid
            )));
        }
        if meta.file_type().is_socket()
            && let Ok(mut stream) = UnixStream::connect(&path)
        {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
            let _ = stream.write_all(&[0xFF]);
            drop(stream);
            return Err(LegacyBridgeBindError::AlreadyActive);
        }
        if let Err(err) = std::fs::remove_file(&path) {
            return Err(LegacyBridgeBindError::Io(format!(
                "remove stale socket {} failed: {err}",
                path.display()
            )));
        }
    }
    let listener = UnixListener::bind(&path).map_err(|err| {
        LegacyBridgeBindError::Io(format!("bind {} failed: {err}", path.display()))
    })?;
    if let Err(err) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
        dlog!(
            "[single-instance] set permissions 0600 on {} failed: {err}",
            path.display()
        );
    }
    let (dev, ino) = match std::fs::symlink_metadata(&path) {
        Ok(meta) => (meta.dev(), meta.ino()),
        Err(err) => {
            let _ = std::fs::remove_file(&path);
            return Err(LegacyBridgeBindError::Io(format!(
                "stat bound socket {} failed: {err}",
                path.display()
            )));
        }
    };
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_thread = stop.clone();
    let spawn_res = std::thread::Builder::new()
        .name("sayit-legacy-si-bridge".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                let Ok(stream) = incoming else {
                    if stop_thread.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    continue;
                };
                let mut peer_uid: libc::uid_t = 0;
                let mut peer_gid: libc::gid_t = 0;
                let peer_ok = unsafe {
                    libc::getpeereid(stream.as_raw_fd(), &mut peer_uid, &mut peer_gid) == 0
                };
                if !peer_ok || peer_uid != current_uid {
                    dlog!(
                        "[single-instance] dropped legacy bridge connection from unexpected peer (ok={peer_ok}, peer_uid={peer_uid}, expected_uid={current_uid})"
                    );
                    continue;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                let mut buf = Vec::new();
                let _ = stream.take(64 * 1024).read_to_end(&mut buf);
                if stop_thread.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                if let Some((args, cwd)) = parse_legacy_bridge_payload(&buf) {
                    dlog!(
                        "[single-instance] intercepted legacy webview launch request (args={})",
                        args.len()
                    );
                    on_launch(LegacyBridgeLaunch { args, cwd });
                }
            }
        });
    if let Err(err) = spawn_res {
        let _ = std::fs::remove_file(&path);
        return Err(LegacyBridgeBindError::Io(format!(
            "spawn legacy bridge thread failed: {err}"
        )));
    }
    *guard = Some(LegacyBridgeSocket {
        path,
        dev,
        ino,
        stop,
    });
    Ok(())
}

#[cfg(target_os = "macos")]
fn stop_macos_legacy_bridge_socket_in(slot: &std::sync::Mutex<Option<LegacyBridgeSocket>>) {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;

    let entry = match slot.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    let Some(entry) = entry else {
        return;
    };
    entry.stop.store(true, std::sync::atomic::Ordering::Release);
    let same_inode = std::fs::symlink_metadata(&entry.path)
        .ok()
        .is_some_and(|meta| meta.dev() == entry.dev && meta.ino() == entry.ino);
    if same_inode {
        // 先唤醒阻塞中的 accept 线程，再同步 unlink 自己创建的套接字，避免重启前残留。
        let _ = UnixStream::connect(&entry.path);
        let _ = std::fs::remove_file(&entry.path);
    }
}

/// 获取 macOS 单实例排他锁；已有实例持有锁时返回 `Err(())`，
/// 使用 `--data-dir` / `SAYIT_DATA_DIR` 隔离模式时跳过加锁并返回 `Ok(())`。
#[cfg(target_os = "macos")]
pub fn acquire_macos_instance_lock() -> Result<(), ()> {
    if identity::cli_or_env_data_dir().is_some() {
        return Ok(());
    }
    acquire_macos_instance_lock_in(&macos_instance_lock_dir(), &MACOS_INSTANCE_LOCK)
}

/// 原生正式版在通过旧版检测并持有排他锁后，反向占用 `/tmp/com_henjicc_sayit_si.sock`，
/// 使随后误启动的旧 WebView 版被其单实例插件拦截并唤醒当前原生实例，避免双进程并发写库。
#[cfg(target_os = "macos")]
pub fn start_macos_legacy_bridge_socket() -> Result<(), LegacyBridgeBindError> {
    if identity::IS_BETA || identity::cli_or_env_data_dir().is_some() {
        return Ok(());
    }
    let tx = legacy_bridge_channel().0.clone();
    let res = bind_macos_legacy_bridge_socket_in(
        std::path::Path::new("/tmp"),
        &MACOS_LEGACY_BRIDGE_SOCKET,
        move |launch| {
            let _ = tx.send(launch);
        },
    );
    if let Err(LegacyBridgeBindError::Io(ref err)) = res {
        dlog!("[single-instance] start legacy bridge socket failed: {err}");
    }
    res
}

/// 释放 macOS 单实例排他锁并关闭/清理本进程创建的跨代防双开套接字（重启拉起新实例前与进程退出时调用）。
#[cfg(target_os = "macos")]
pub fn release_macos_instance_lock() {
    // 先清理 /tmp 桥接套接字再释放文件锁，确保重启的新实例拿到锁后不会误判旧套接字存活。
    stop_macos_legacy_bridge_socket_in(&MACOS_LEGACY_BRIDGE_SOCKET);
    release_macos_instance_lock_from(&MACOS_INSTANCE_LOCK);
}

#[cfg(any(target_os = "macos", all(test, any(windows, target_os = "macos"))))]
fn macos_app_bundle_from_exe(exe: &std::path::Path) -> Option<&std::path::Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then_some(bundle)
}

#[cfg(any(target_os = "macos", all(test, any(windows, target_os = "macos"))))]
fn macos_activate_open_args(
    exe: Option<&std::path::Path>,
    is_beta: bool,
    product_id: &str,
    sayit_files: &[std::path::PathBuf],
) -> Vec<std::ffi::OsString> {
    let mut args = Vec::with_capacity(2 + sayit_files.len());
    if is_beta
        && let Some(bundle) = exe.and_then(macos_app_bundle_from_exe)
    {
        args.push(std::ffi::OsString::from("-a"));
        args.push(bundle.as_os_str().to_os_string());
    } else {
        args.push(std::ffi::OsString::from("-b"));
        args.push(std::ffi::OsString::from(product_id));
    }
    args.extend(sayit_files.iter().map(|p| p.as_os_str().to_os_string()));
    args
}

/// 已有原生实例运行时，非阻塞激活已运行应用并转发本次 CLI 传入的 `.sayit` 路径（触发 `on_reopen` / `openURLs`）。
#[cfg(target_os = "macos")]
pub fn activate_running_macos_instance() {
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let files = collect_sayit_paths(std::env::args_os().skip(1), &cwd);
    let exe = std::env::current_exe().ok();
    let args = macos_activate_open_args(
        exe.as_deref(),
        identity::IS_BETA,
        identity::PRODUCT_ID,
        &files,
    );
    if let Err(err) = std::process::Command::new("/usr/bin/open")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        dlog!("[single-instance] activate running instance via /usr/bin/open failed: {err}");
    }
}

#[cfg(any(target_os = "macos", all(test, any(windows, target_os = "macos"))))]
fn is_legacy_webview_macos_socket_name(name: &str) -> bool {
    if name == "com_henjicc_sayit_si.sock" {
        return true;
    }
    let Some(mid) = name
        .strip_prefix("com_henjicc_sayit_")
        .and_then(|rest| rest.strip_suffix("_si.sock"))
    else {
        return false;
    };
    !mid.is_empty() && !mid.contains("nshbeta")
}

#[cfg(target_os = "macos")]
fn has_active_legacy_webview_socket_in(dir: &std::path::Path) -> bool {
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let current_uid = unsafe { libc::geteuid() };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !is_legacy_webview_macos_socket_name(name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_socket() || meta.uid() != current_uid {
            continue;
        }
        if let Ok(mut stream) = UnixStream::connect(&path) {
            // 旧版 tauri-plugin-single-instance 2.4.2 用 read_to_string 解析单实例载荷；
            // 写入单字节非法 UTF-8（0xFF）会让其静默忽略本次探测连接，避免把旧版主窗口拉到前台。
            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
            let _ = stream.write_all(&[0xFF]);
            drop(stream);
            return true;
        }
    }
    false
}

/// 探测 `/tmp` 下是否存在活跃监听的旧 WebView 版单实例套接字，防止新旧双进程并发写库。
#[cfg(target_os = "macos")]
pub fn has_active_legacy_webview_macos_instance() -> bool {
    has_active_legacy_webview_socket_in(std::path::Path::new("/tmp"))
}

/// 检测到旧 WebView 版仍在运行时输出日志并以系统原生提醒框通知用户先退出旧版。
#[cfg(target_os = "macos")]
pub fn notify_legacy_webview_macos_running() {
    use std::ffi::c_void;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_USER_NOTIFICATION_CAUTION_ALERT_LEVEL: usize = 2;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> *const c_void;
        fn CFUserNotificationDisplayAlert(
            timeout: f64,
            flags: usize,
            icon_url: *const c_void,
            sound_url: *const c_void,
            localization_url: *const c_void,
            alert_header: *const c_void,
            alert_message: *const c_void,
            default_button_title: *const c_void,
            alternate_button_title: *const c_void,
            other_button_title: *const c_void,
            response_flags: *mut usize,
        ) -> i32;
        fn CFRelease(cf: *const c_void);
    }

    let loc = i18n::resolve("");
    let title = i18n::t_for(loc, "说吧!");
    let body = i18n::t_for(
        loc,
        "检测到旧版「说吧！」仍在运行，请先从状态栏退出旧版后再启动新版，以避免数据冲突。",
    );
    let ok_btn = i18n::t_for(loc, "知道了");
    dlog!("[single-instance] {body}");
    unsafe {
        let make_cf = |s: &str| {
            CFStringCreateWithBytes(
                std::ptr::null(),
                s.as_ptr(),
                s.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        let cf_title = make_cf(title.as_ref());
        let cf_body = make_cf(body.as_ref());
        let cf_ok = make_cf(ok_btn.as_ref());
        if !cf_title.is_null() && !cf_body.is_null() && !cf_ok.is_null() {
            let mut response: usize = 0;
            // CoreFoundation 系统级弹窗由 UserNotificationCenter 呈现，无需 AppKit/TTY 且置顶于所有窗口。
            let _ = CFUserNotificationDisplayAlert(
                15.0,
                K_CF_USER_NOTIFICATION_CAUTION_ALERT_LEVEL,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                cf_title,
                cf_body,
                cf_ok,
                std::ptr::null(),
                std::ptr::null(),
                &mut response,
            );
        }
        if !cf_title.is_null() {
            CFRelease(cf_title);
        }
        if !cf_body.is_null() {
            CFRelease(cf_body);
        }
        if !cf_ok.is_null() {
            CFRelease(cf_ok);
        }
    }
}

#[cfg(target_os = "macos")]
fn activate_macos_app_on_main(app: *mut std::ffi::c_void) {
    use std::ffi::{c_char, c_schar, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    unsafe {
        let responds_sel = sel_registerName(c"respondsToSelector:".as_ptr());
        let activate_sel = sel_registerName(c"activate".as_ptr());
        let send_responds: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_schar =
            std::mem::transmute(objc_msgSend as *const ());
        if send_responds(app, responds_sel, activate_sel) != 0 {
            let send_void: unsafe extern "C" fn(*mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            send_void(app, activate_sel);
        }
        // macOS 14+ 合作式 `activate` 在从 Accessory 切回或点击状态栏菜单时可能被系统忽略，
        // 追加 `activateIgnoringOtherApps:YES` 强制前置窗口与顶部菜单栏。
        let send_activate_legacy: unsafe extern "C" fn(*mut c_void, *mut c_void, c_schar) =
            std::mem::transmute(objc_msgSend as *const ());
        send_activate_legacy(
            app,
            sel_registerName(c"activateIgnoringOtherApps:".as_ptr()),
            1,
        );
    }
}

#[cfg(target_os = "macos")]
fn activate_macos_app() {
    let _ = nsh_core::element::run_on_main_thread(|| {
        use std::ffi::{c_char, c_void};
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {}
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            if cls.is_null() {
                return;
            }
            let send_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let app = send_obj(cls, sel_registerName(c"sharedApplication".as_ptr()));
            if !app.is_null() {
                activate_macos_app_on_main(app);
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn set_macos_dock_visibility(visible: bool) {
    // AppKit NSApplication.setActivationPolicy 必须在主线程调用，禁止在引擎线程直接发送 ObjC 消息。
    let _ = nsh_core::element::run_on_main_thread(move || {
        use std::ffi::{c_char, c_schar, c_void};
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {}
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            if cls.is_null() {
                return;
            }
            let send_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let send_policy: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) -> c_schar =
                std::mem::transmute(objc_msgSend as *const ());
            let app = send_obj(cls, sel_registerName(c"sharedApplication".as_ptr()));
            if !app.is_null() {
                // 0 = NSApplicationActivationPolicyRegular (显示 Dock 图标)
                // 1 = NSApplicationActivationPolicyAccessory (隐藏 Dock 图标，仅保留状态栏图标)
                let policy: isize = if visible { 0 } else { 1 };
                let _ = send_policy(
                    app,
                    sel_registerName(c"setActivationPolicy:".as_ptr()),
                    policy,
                );
                if visible {
                    activate_macos_app_on_main(app);
                }
            }
        }
        // ActivationPolicy 切换完成后异步重断言原生浮层层级，防止 Split View / 全屏空间中浮层退化。
        crate::overlay_host::raise_visible_panels();
    });
}

#[cfg(any(windows, target_os = "macos"))]
fn tray_icon_src() -> nsh_core::element::ImageSrc {
    // macOS 状态栏与 Windows 托盘底层均由 nsh 平台层按系统深浅色自动着色模板 SVG。
    #[cfg(target_os = "macos")]
    {
        nsh_core::element::ImageSrc::svg_markup(include_str!(
            "../../src-tauri/icons/source/tray-macos.svg"
        ))
    }
    #[cfg(windows)]
    {
        nsh_core::element::ImageSrc::svg_markup(include_str!(
            "../../src-tauri/icons/source/tray-windows-light.svg"
        ))
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn collect_sayit_paths<I, S>(args: I, cwd: &str) -> Vec<std::path::PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let base = (!cwd.trim().is_empty()).then(|| std::path::PathBuf::from(cwd));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in args {
        let mut path = std::path::PathBuf::from(raw.as_ref());
        if path.is_relative()
            && let Some(dir) = &base
        {
            path = dir.join(path);
        }
        let is_sayit = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("sayit"));
        if !is_sayit || !path.is_file() {
            continue;
        }
        let canon = std::fs::canonicalize(&path).unwrap_or(path);
        let dedup_key = if cfg!(windows) {
            canon.to_string_lossy().to_ascii_lowercase()
        } else {
            canon.to_string_lossy().into_owned()
        };
        if seen.insert(dedup_key) {
            out.push(canon);
        }
    }
    out
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_backdrop(glass_enabled: bool, glass_material: &str) -> nsh_core::desktop::Backdrop {
    if !glass_enabled {
        return nsh_core::desktop::Backdrop::None;
    }
    match glass_material {
        "hudWindow" | "hud" => nsh_core::desktop::Backdrop::Hud,
        "popover" | "content" => nsh_core::desktop::Backdrop::Popover,
        "underWindow" | "underWindowBackground" => nsh_core::desktop::Backdrop::Window,
        _ => nsh_core::desktop::Backdrop::Sidebar,
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_attributes_for(glass_enabled: bool, glass_material: &str) -> WindowAttributes {
    let mut attrs = WindowAttributes::default();
    let mut title = nsh_core::desktop::TitleBarOptions::default();
    title.style = nsh_core::desktop::TitleBarStyle::Hidden;
    title.height = Some(px(42.));
    attrs.title_bar = Some(title);
    // 保留系统标题栏框架以绘制 Windows 原生最小化/最大化/关闭按钮；玻璃材质由 DWM backdrop 承载，不能设为 transparent（会退化为无边框 WS_POPUP）。
    attrs.backdrop = Some(studio_backdrop(glass_enabled, glass_material));
    attrs.min_size = Some(Some(size(px(400.), px(360.))));
    attrs
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_attributes() -> WindowAttributes {
    studio_attributes_for(false, "sidebar")
}

#[cfg(any(windows, target_os = "macos"))]
const MIC_POLL_FOREGROUND: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(any(windows, target_os = "macos"))]
const MIC_POLL_BACKGROUND: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(any(windows, target_os = "macos"))]
fn mic_poll_interval(foreground: bool) -> std::time::Duration {
    if foreground {
        MIC_POLL_FOREGROUND
    } else {
        MIC_POLL_BACKGROUND
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn is_captions_running(busy: Option<(Page, Activity)>) -> bool {
    matches!(busy, Some((Page::Captions, Activity::Preparing | Activity::Mic)))
}

#[cfg(any(windows, target_os = "macos"))]
fn should_idle_reclaim(exiting: bool, audio_busy: bool, file_busy: bool) -> bool {
    !exiting && !audio_busy && !file_busy
}

#[cfg(any(windows, target_os = "macos"))]
fn idle_reclaim_blocking() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
        // SAFETY: 仅整理当前进程默认堆并回收空闲堆段，不触碰活跃分配也不强制换出常驻模型物理页。
        unsafe {
            if let Ok(heap) = GetProcessHeap() {
                let _ = HeapCompact(heap, HEAP_FLAGS(0));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: 传入 NULL/0 通知 libmalloc 回收各分配区空闲页，线程安全且不触碰活跃对象。
        unsafe {
            let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// 主窗口收起到托盘或隐藏后在阻塞线程池归还空闲堆块：
/// 退出中或音频/文件任务活跃时跳过，避免阻塞 UI 线程或影响前台后台识别延迟。
#[cfg(any(windows, target_os = "macos"))]
fn idle_reclaim(s: Studio) {
    let exiting = s.exiting.try_with(|v| *v).unwrap_or(true);
    if exiting {
        return;
    }
    if !should_idle_reclaim(
        false,
        s.audio_busy_untracked(),
        s.file_busy.get_untracked().is_some(),
    ) {
        return;
    }
    static IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    let _ = nsh_core::element::blocking(|| {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _reset = Reset;
        idle_reclaim_blocking();
    });
}

#[cfg(any(windows, target_os = "macos"))]
fn studio_window(s: Studio) {
    if s.preview {
        return;
    }
    #[cfg(target_os = "macos")]
    set_macos_dock_visibility(true);
    let window = desk::window()
        .id("studio")
        .title(move || {
            let loc = i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
            i18n::t_for(loc, identity::APP_TITLE).into_owned()
        })
        .default_size(studio_default_size())
        .restore_bounds(true)
        .attributes(studio_attributes())
        .attributes(move || {
            let mut attrs = WindowAttributes::default();
            attrs.backdrop = Some(s.prefs.with(|p| {
                studio_backdrop(p.orb.glass_enabled, &p.orb.glass_material)
            }));
            attrs
        })
        .on_close_press(move |_| {
            // 关闭主窗口仅收起到托盘，绝不中断正在进行的实时字幕、会议录音或语音听写，
            // 同时复位快捷键录制态与仅预览态的桌面字幕条。
            s.stop_caption_preview_if_idle();
            #[cfg(windows)]
            crate::win_hotkey::set_capturing(false);
            #[cfg(target_os = "macos")]
            {
                crate::shortcuts::set_macos_capturing(false);
                set_macos_dock_visibility(false);
            }
        })
        .content(move || {
            engine::residency::studio_opened();
            // 使用独立于 reactive owner 生命周期的原子标志去重，确保 cleanup 在 owner 释放子节点后
            // 仍可安全读取且单次窗口关闭（visible: true->false 与 cleanup）最多触发一次回收。
            let was_visible = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let was_visible_cleanup = was_visible.clone();
            effect(move || {
                let state = desk::window_state();
                let visible = state.as_ref().is_some_and(|w| w.visible);
                s.foreground
                    .set(visible && state.as_ref().is_some_and(|w| w.focused));
                if was_visible.swap(visible, std::sync::atomic::Ordering::AcqRel) && !visible {
                    s.stop_caption_preview_if_idle();
                    idle_reclaim(s);
                }
            });
            cleanup(move || {
                s.foreground.try_set(false);
                s.stop_caption_preview_if_idle();
                if was_visible_cleanup.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    idle_reclaim(s);
                }
            });
            workspace::workspace(s)
        });
    if let Some(handle) = desk::open_window(window) {
        #[cfg(target_os = "macos")]
        {
            handle.focus();
            activate_macos_app();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = handle;
    } else {
        s.message.set(
            if identity::IS_BETA {
                "无法打开测试版主窗口"
            } else {
                "无法打开主窗口"
            }
            .into(),
        )
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn toggle_dictation(s: Studio) {
    match s.busy.get_untracked() {
        Some((Page::Dictation, Activity::Mic)) => s.stop(),
        Some(_) if !s.is_dev_smart_test_untracked() => studio_window(s),
        _ => {
            if !s.try_go(Page::Dictation) {
                return;
            }
            studio_window(s);
            s.start(Page::Dictation, engine::Source::Live)
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod delivery;
#[cfg(any(windows, target_os = "macos"))]
mod gestures;
#[cfg(any(windows, target_os = "macos"))]
mod ocr;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod screenshot;
#[cfg(windows)]
pub use screenshot::render_snapshot;

#[component]
pub fn SayIt() -> impl IntoElement {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        mobile::home(true, false)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        desktop_app()
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn init_sdk_host() {
    static INIT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        if let Some(handle) = crate::engine::local_runtime_handle() {
            sayit_sdk_host::configure_runtime_handle(handle);
        }
        sayit_sdk_host::local_llm::configure_engine_path(crate::engine::resolve_llm_engine_path());

        #[cfg(target_os = "macos")]
        let clear_macos_webkit_hosts = Some(std::sync::Arc::new(|hosts: &[String]| {
            if !crate::macos_native::clear_webkit_browsing_data_for_hosts(hosts) {
                crate::dlog!(
                    "[webkit] failed to clear macOS WKWebView browsing data for hosts: {}",
                    hosts.join(", ")
                );
            }
        })
            as std::sync::Arc<dyn Fn(&[String]) + Send + Sync>);
        #[cfg(not(target_os = "macos"))]
        let clear_macos_webkit_hosts = None;

        #[cfg(target_os = "macos")]
        let macos_preferred_language = Some(std::sync::Arc::new(
            crate::macos_native::system_preferred_language,
        )
            as std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>);
        #[cfg(not(target_os = "macos"))]
        let macos_preferred_language = None;

        sayit_sdk_host::install_hooks(sayit_sdk_host::HostHooks {
            diagnostics_event: Some(std::sync::Arc::new(|level, event, payload| {
                crate::dlog!("[{level}] {event}: {payload}");
            })),
            dev_trace_mark: Some(std::sync::Arc::new(|name, data| {
                crate::dlog!("[dev_trace] {name}: {data}");
            })),
            data_root: Some(std::sync::Arc::new(
                crate::settings_ext::cached_effective_data_dir,
            )),
            is_migrating: Some(std::sync::Arc::new(
                crate::settings_ext::is_data_root_op_active,
            )),
            is_obs_port: Some(std::sync::Arc::new(|port| {
                port == crate::broadcast::active_port()
                    || port == identity::OBS_PORT
                    || port == 57321
                    || port == 57322
            })),
            is_model_yielded: Some(std::sync::Arc::new(
                crate::engine::residency::is_model_yielded,
            )),
            clear_macos_webkit_hosts,
            macos_preferred_language,
            read_clipboard: Some(std::sync::Arc::new(|| {
                crate::snippets::render_content("{{clipboard}}")
            })),
            debug_log: Some(std::sync::Arc::new(|tag, msg| {
                crate::dlog!("[{tag}] {msg}");
            })),
        });
        sayit_sdk_host::host::set_ui_locale(crate::i18n::active_tag());
    });
}

#[cfg(any(windows, target_os = "macos"))]
fn desktop_app() -> AnyElement {
    let _ = crate::settings_ext::effective_data_dir();
    #[cfg(target_os = "macos")]
    startup::migrate_legacy_macos_autostart();
    init_sdk_host();
    let s = Studio::new(true);
    i18n::set_active(i18n::resolve(
        &s.prefs.with_untracked(|p| p.ui_locale.clone()),
    ));
    sayit_sdk_host::host::set_ui_locale(i18n::active_tag());
    overlay_host::start();
    answer::attach(s);
    cleanup(system_mute::restore_system_mute_if_active);
    engine::residency::watch(s);
    cues::configure(s);
    settings_ext::watch_updates(s);
    #[cfg(windows)]
    ime_panel::watch(s);
    let microphone = computed(move || s.microphone());
    effect(move || {
        let (name, hold) = microphone.get();
        if let Err(e) = s.input.get().configure(name, hold) {
            s.message.set(e)
        }
    });
    shortcuts::bind(s, true);
    desk::set_quit_mode(QuitMode::Explicit);
    desk::on_quit_request(move || s.quit());
    let tray_mics = signal(Vec::<String>::new());
    let last_mic_scan = stored(None::<std::time::Instant>);
    let refresh_tray_mics = move || {
        if s.audio_busy_untracked() {
            return;
        }
        if last_mic_scan
            .get()
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(1200))
        {
            return;
        }
        last_mic_scan.replace(Some(std::time::Instant::now()));
        s.spawn_app(async move {
            if let Ok(Ok(list)) = nsh_core::element::blocking(|| engine::devices(false)).await {
                let names: Vec<String> = list
                    .into_iter()
                    .filter_map(|d| match d {
                        engine::Device::Input(name) if !name.is_empty() => Some(name),
                        _ => None,
                    })
                    .collect();
                if tray_mics.try_get().as_ref() != Some(&names) {
                    let _ = tray_mics.try_set(names);
                }
            }
        });
    };
    refresh_tray_mics();
    // NSH 托盘 API 不提供右键菜单弹出前/悬停回调：主窗口隐藏或后台驻留时放缓至 30 秒轮询，
    // 仅在窗口可见且聚焦时按 10 秒同步麦克风热插拔；音频占用期间始终跳过设备枚举。
    spawn(async move {
        loop {
            let interval = mic_poll_interval(s.foreground.try_get().unwrap_or(false));
            nsh_core::prelude::timer(interval).await;
            if s.exiting.try_with(|v| *v).unwrap_or(true) {
                break;
            }
            if !s.audio_busy_untracked() {
                refresh_tray_mics();
            }
        }
    });
    effect(move || {
        if s.foreground.get() {
            refresh_tray_mics();
        }
    });
    let tray_state = computed(move || {
        let loc = i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
        let captions_running = is_captions_running(s.busy.get());
        let mode_locked = s.mode_switch_locked();
        let polish_locked = s.mode_locked();
        let (orb_enabled, polish, execution, mic) = s.prefs.with(|p| {
            (p.orb.enabled, p.polish, p.execution, p.mic.clone())
        });
        let mics = tray_mics.get();
        let installed = s.installed.get();
        let (model_updates, plugin_updates, app_updates) = s.prefs.with(|p| {
            let m = s.downloads.visible_update_count(p, installed);
            let pl = s.plugins.update_count(p);
            let app = usize::from(s.update_check.with(|u| {
                u.available.as_ref().is_some_and(|rel| {
                    p.updater.ignored_app_version != rel.version
                        || u.downloading
                        || u.ready_path.is_some()
                })
            }));
            (m, pl, app)
        });
        (
            loc,
            captions_running,
            mode_locked,
            polish_locked,
            orb_enabled,
            polish,
            execution,
            mic,
            mics,
            (app_updates, model_updates, plugin_updates),
        )
    });
    effect(move || {
        use application::ExecutionMode;
        let (
            loc,
            captions_running,
            mode_locked,
            polish_locked,
            orb_enabled,
            polish,
            execution,
            mic,
            mics,
            (app_updates, model_updates, plugin_updates),
        ) = tray_state.get();
        i18n::set_active(loc);
        sayit_sdk_host::host::set_ui_locale(i18n::active_tag());
        let tr = |zh: &str, hant: &str, en: &str| match loc {
            i18n::Locale::ZhHans => zh.to_owned(),
            i18n::Locale::ZhHant => hant.to_owned(),
            i18n::Locale::En => en.to_owned(),
        };
        let mode_menu = desk::MenuItem::submenu(
            tr("运行模式", "執行模式", "Run Mode"),
            [
                desk::MenuItem::new(tr("自定义", "自訂", "Custom"))
                    .checked(execution == ExecutionMode::Custom)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_switch_locked() {
                            s.switch_execution(ExecutionMode::Custom);
                        }
                    }),
                desk::MenuItem::new(tr("纯本地", "純本機", "Local Only"))
                    .checked(execution == ExecutionMode::Local)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_switch_locked() {
                            s.switch_execution(ExecutionMode::Local);
                        }
                    }),
                desk::MenuItem::new(tr("纯云端", "純雲端", "Cloud Only"))
                    .checked(execution == ExecutionMode::Cloud)
                    .disabled(mode_locked)
                    .on_select(move || {
                        if !s.mode_switch_locked() {
                            s.switch_execution(ExecutionMode::Cloud);
                        }
                    }),
            ],
        );
        let mut mic_items = vec![
            desk::MenuItem::new(tr("系统默认", "系統預設", "System Default"))
                .checked(mic.is_empty())
                .on_select(move || s.prefs.update(|p| p.mic.clear())),
        ];
        if !mics.is_empty() {
            mic_items.push(desk::MenuItem::separator());
            for name in mics {
                let checked = name == mic;
                let selected = name.clone();
                mic_items.push(
                    desk::MenuItem::new(name)
                        .checked(checked)
                        .on_select(move || {
                            let target = selected.clone();
                            s.prefs.update(|p| p.mic = target);
                        }),
                );
            }
        }
        let mic_menu = desk::MenuItem::submenu(tr("麦克风", "麥克風", "Microphone"), mic_items);
        let open_page = move |page: Page| {
            studio_window(s);
            let _ = s.try_go(page);
        };
        let mut items = vec![
            desk::MenuItem::new(tr("打开说吧!", "開啟說吧!", "Open SayIt")).on_select(move || {
                refresh_tray_mics();
                studio_window(s);
            }),
        ];
        if app_updates + model_updates + plugin_updates > 0 {
            let mut parts: Vec<String> = Vec::new();
            if app_updates > 0 {
                parts.push(tr("软件", "軟體", "App"));
            }
            if model_updates > 0 {
                parts.push(match loc {
                    i18n::Locale::ZhHans => format!("{model_updates} 个模型"),
                    i18n::Locale::ZhHant => format!("{model_updates} 個模型"),
                    i18n::Locale::En => format!(
                        "{model_updates} {}",
                        if model_updates == 1 { "model" } else { "models" }
                    ),
                });
            }
            if plugin_updates > 0 {
                parts.push(match loc {
                    i18n::Locale::ZhHans => format!("{plugin_updates} 个插件"),
                    i18n::Locale::ZhHant => format!("{plugin_updates} 個外掛"),
                    i18n::Locale::En => format!(
                        "{plugin_updates} {}",
                        if plugin_updates == 1 { "plugin" } else { "plugins" }
                    ),
                });
            }
            let summary = parts.join(" + ");
            let label = match loc {
                i18n::Locale::ZhHans => format!("发现可用更新（{summary}）…"),
                i18n::Locale::ZhHant => format!("發現可用更新（{summary}）…"),
                i18n::Locale::En => format!("Updates Available ({summary})…"),
            };
            items.push(desk::MenuItem::new(label).on_select(move || {
                studio_window(s);
                if s.maintenance_busy_untracked().is_some() {
                    return;
                }
                if s.prefs.with_untracked(|p| p.needs_setup)
                    || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                {
                    s.message
                        .set("请先完成首次设置引导后再查看更新".into());
                    return;
                }
                s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
            }));
        }
        items.extend([
            desk::MenuItem::separator(),
            desk::MenuItem::new(if captions_running {
                tr("停止实时字幕", "停止即時字幕", "Stop Live Subtitles")
            } else {
                tr("开始实时字幕", "開始即時字幕", "Start Live Subtitles")
            })
            .on_select(move || {
                refresh_tray_mics();
                if is_captions_running(s.busy.get_untracked()) {
                    s.stop();
                } else if s.prefs.with_untracked(|p| p.needs_setup)
                    || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                {
                    studio_window(s);
                    s.message
                        .set("请先完成首次设置引导后再开启实时字幕".into());
                } else if s.audio_busy_untracked() {
                    studio_window(s);
                    s.message
                        .set("当前有其他任务正在进行，请先结束后再开启实时字幕".into());
                } else {
                    s.start(Page::Captions, engine::Source::Live);
                }
            }),
            desk::MenuItem::new(tr("悬浮球", "懸浮球", "Floating Orb"))
                .checked(orb_enabled)
                .on_select(move || {
                    if crate::orb::is_session_active()
                        && s.prefs.with_untracked(|p| p.orb.enabled)
                    {
                        s.message.set("当前正在使用悬浮球听写，请先结束本次听写".into());
                        return;
                    }
                    s.prefs.update(|p| p.orb.enabled = !p.orb.enabled);
                }),
            desk::MenuItem::new(tr("智能处理", "智慧處理", "Smart Polish"))
                .checked(polish)
                .disabled(polish_locked)
                .on_select(move || {
                    if s.mode_locked() {
                        return;
                    }
                    let block_reason = s.prefs.with_untracked(|p| {
                        if !p.polish && p.dictation_service().is_none() {
                            if p.execution == ExecutionMode::Cloud {
                                Some("纯云端模式下请先在「模型与服务」配置在线润色模型")
                            } else if p.dictation_route().is_some() {
                                Some("请先选择在线润色模型")
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    });
                    if let Some(msg) = block_reason {
                        studio_window(s);
                        s.message.set(msg.into());
                        let _ = s.try_go(Page::Models);
                        return;
                    }
                    s.prefs.update(|p| p.polish = !p.polish);
                }),
            mode_menu,
            mic_menu,
            desk::MenuItem::separator(),
            desk::MenuItem::new(tr("转写录音…", "轉錄錄音…", "Transcribe Audio…"))
                .on_select(move || open_page(Page::Transcript)),
            desk::MenuItem::new(tr("历史记录", "歷史紀錄", "History")).on_select(move || {
                studio_window(s);
                if s.maintenance_busy_untracked().is_some() {
                    return;
                }
                workspace::show_history(s);
            }),
            desk::MenuItem::new(tr("设置…", "設定…", "Settings…"))
                .on_select(move || open_page(Page::Settings)),
            desk::MenuItem::separator(),
            desk::MenuItem::new(tr("退出说吧!", "結束說吧!", "Quit SayIt"))
                .on_select(move || s.quit()),
        ]);
        desk::set_tray(
            desk::tray()
                .icon(tray_icon_src())
                .tooltip(i18n::t_for(loc, identity::APP_TITLE).into_owned())
                .on_click(move |_| {
                    refresh_tray_mics();
                    studio_window(s);
                })
                .menu(items),
        );
    });
    #[cfg(target_os = "macos")]
    {
        let menu_locale = computed(move || {
            i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()))
        });
        effect(move || {
            use nsh_core::desktop::MenuRole;
            let loc = menu_locale.get();
            let tr = |zh: &str, hant: &str, en: &str| match loc {
                i18n::Locale::ZhHans => zh.to_owned(),
                i18n::Locale::ZhHant => hant.to_owned(),
                i18n::Locale::En => en.to_owned(),
            };
            let app_name = i18n::t_for(loc, identity::APP_TITLE).into_owned();
            let about_label = if identity::IS_BETA {
                tr("关于说吧！测试版", "關於說吧！測試版", "About SayIt Beta")
            } else {
                tr("关于说吧!", "關於說吧!", "About SayIt")
            };
            let hide_label = if identity::IS_BETA {
                tr("隐藏说吧！测试版", "隱藏說吧！測試版", "Hide SayIt Beta")
            } else {
                tr("隐藏说吧!", "隱藏說吧!", "Hide SayIt")
            };
            let quit_label = if identity::IS_BETA {
                tr("退出说吧！测试版", "結束說吧！測試版", "Quit SayIt Beta")
            } else {
                tr("退出说吧!", "結束說吧!", "Quit SayIt")
            };
            desk::set_application_menu(vec![
                desk::MenuItem::submenu(
                    app_name,
                    [
                        desk::MenuItem::new(about_label).on_select(move || {
                            studio_window(s);
                            if s.maintenance_busy_untracked().is_some()
                                || s.prefs.with_untracked(|p| p.needs_setup)
                                || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                            {
                                return;
                            }
                            s.modal.set(Some((Page::Settings, 0)));
                        }),
                        desk::MenuItem::new(tr("检查更新…", "檢查更新…", "Check for Updates…"))
                            .on_select(move || {
                                studio_window(s);
                                if s.maintenance_busy_untracked().is_some() {
                                    return;
                                }
                                if s.prefs.with_untracked(|p| p.needs_setup)
                                    || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                                {
                                    s.message
                                        .set("请先完成首次设置引导后再查看更新".into());
                                    return;
                                }
                                s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
                                if !s.update_check.with_untracked(|u| {
                                    u.checking
                                        || u.downloading
                                        || u.installing
                                        || u.rollback.downloading
                                        || u.rollback.launching
                                        || u.ready_path.is_some()
                                }) {
                                    crate::settings_ext::check_updates_now(s, true);
                                }
                            }),
                        desk::MenuItem::separator(),
                        desk::MenuItem::new(tr("设置…", "設定…", "Settings…"))
                            .shortcut("mod+,")
                            .on_select(move || {
                                studio_window(s);
                                let _ = s.try_go(Page::Settings);
                            }),
                        desk::MenuItem::separator(),
                        desk::MenuItem::role(MenuRole::Hide).label(hide_label),
                        desk::MenuItem::role(MenuRole::HideOthers)
                            .label(tr("隐藏其他", "隱藏其他", "Hide Others")),
                        desk::MenuItem::role(MenuRole::ShowAll)
                            .label(tr("全部显示", "顯示全部", "Show All")),
                        desk::MenuItem::separator(),
                        desk::MenuItem::new(quit_label)
                            .shortcut("mod+q")
                            .on_select(move || s.quit()),
                    ],
                ),
                desk::MenuItem::submenu(
                    tr("编辑", "編輯", "Edit"),
                    [
                        desk::MenuItem::role(MenuRole::Undo).label(tr("撤销", "還原", "Undo")),
                        desk::MenuItem::role(MenuRole::Redo).label(tr("重做", "重做", "Redo")),
                        desk::MenuItem::separator(),
                        desk::MenuItem::role(MenuRole::Cut).label(tr("剪切", "剪下", "Cut")),
                        desk::MenuItem::role(MenuRole::Copy).label(tr("拷贝", "拷貝", "Copy")),
                        desk::MenuItem::role(MenuRole::Paste).label(tr("粘贴", "貼上", "Paste")),
                        desk::MenuItem::role(MenuRole::SelectAll)
                            .label(tr("全选", "全選", "Select All")),
                    ],
                ),
                desk::MenuItem::submenu(
                    tr("窗口", "視窗", "Window"),
                    [
                        desk::MenuItem::role(MenuRole::Close)
                            .label(tr("关闭窗口", "關閉視窗", "Close Window")),
                        desk::MenuItem::separator(),
                        desk::MenuItem::role(MenuRole::Minimize)
                            .label(tr("最小化", "最小化", "Minimize")),
                        desk::MenuItem::role(MenuRole::Zoom).label(tr("缩放", "縮放", "Zoom")),
                    ],
                ),
            ]);
        });
    }
    desk::on_reopen(move || {
        if orb::should_suppress_reopen() || overlay_host::recent_nonactivating_interaction() {
            return;
        }
        refresh_tray_mics();
        studio_window(s);
    });
    #[cfg(target_os = "macos")]
    {
        let rx = match legacy_bridge_channel().1.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(mut rx) = rx {
            spawn(async move {
                while let Some(launch) = rx.recv().await {
                    if s.exiting.get() {
                        break;
                    }
                    refresh_tray_mics();
                    studio_window(s);
                    let files = collect_sayit_paths(
                        launch.args.iter().map(String::as_str),
                        &launch.cwd,
                    );
                    if !files.is_empty() {
                        s.plugins.enqueue_inspect(s, files);
                    }
                }
            });
        }
    }
    spawn(async move {
        loop {
            let launch = next_second_instance().await;
            studio_window(s);
            let files = collect_sayit_paths(launch.args.iter().map(String::as_str), &launch.cwd);
            if !files.is_empty() {
                s.plugins.enqueue_inspect(s, files);
            }
        }
    });
    spawn(async move {
        loop {
            let opened = nsh_core::element::next_open_files().await;
            let files = collect_sayit_paths(opened.iter(), "");
            if !files.is_empty() {
                studio_window(s);
                s.plugins.enqueue_inspect(s, files);
            }
        }
    });
    if !startup::tray_only(s) {
        studio_window(s);
    } else {
        #[cfg(target_os = "macos")]
        set_macos_dock_visibility(false);
    }
    // 支持双击或命令行传入一个或多个 .sayit 插件/模型包自动打开安装预览（对齐主分支）。
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cli_sayit_files = collect_sayit_paths(std::env::args_os().skip(1), &cwd);
    if !cli_sayit_files.is_empty() {
        studio_window(s);
        s.plugins.enqueue_inspect(s, cli_sayit_files);
    }
    let desktop_caption = broadcast::route(s);
    orb::attach(s);
    orb_menu::attach(s);
    subtitle_overlay::attach(s, desktop_caption);
    recorder_overlay::attach(s);
    gestures::bind(s);
    #[cfg(target_os = "macos")]
    {
        static PERM_TX: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<u32>> =
            std::sync::OnceLock::new();
        let (perm_tx, mut perm_rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
        let apple_speech_tx = perm_tx.clone();
        let _ = PERM_TX.set(perm_tx);
        macos_native::set_permission_granted_callback(|kind| {
            if kind == macos_native::MacPermissionHelperKind::Accessibility as u32
                || kind == macos_native::MacPermissionHelperKind::InputMonitoring as u32
            {
                shortcuts::refresh_macos_after_permission();
            }
            if let Some(tx) = PERM_TX.get() {
                let _ = tx.send(kind);
            }
        });
        sayit_sdk_host::host::set_apple_speech_ready_callback(std::sync::Arc::new(move || {
            let _ = apple_speech_tx.send(0);
        }));
        spawn(async move {
            while perm_rx.recv().await.is_some() {
                if s.exiting.get() {
                    break;
                }
                if let Some(n) = s.recheck.try_get() {
                    let _ = s.recheck.try_set(n.wrapping_add(1));
                }
            }
        });
    }
    cleanup(|| {
        crate::engine::cloud::acp_shutdown_daemon();
        crate::engine::release_local_llm(None);
        #[cfg(windows)]
        {
            crate::context::probe::shutdown();
            crate::texture::shutdown();
        }
        indicator::finish(None);
        orb::shutdown();
        subtitle_overlay::hide();
        recorder_overlay::hide();
    });
    view()
        .child(settings_ext::context_debug_window(s))
        .into_element()
}

#[cfg(any(windows, target_os = "macos"))]
mod orb_menu;

#[cfg(all(test, any(windows, target_os = "macos")))]
mod studio_window_tests {
    use super::{
        Activity, MIC_POLL_BACKGROUND, MIC_POLL_FOREGROUND, Page, is_captions_running,
        mic_poll_interval, should_idle_reclaim, studio_attributes, studio_attributes_for,
    };
    use nsh_core::desktop::{Backdrop, TitleBarStyle};

    #[test]
    fn captions_running_covers_preparing_and_mic_only() {
        assert!(is_captions_running(Some((Page::Captions, Activity::Preparing))));
        assert!(is_captions_running(Some((Page::Captions, Activity::Mic))));
        assert!(!is_captions_running(Some((Page::Captions, Activity::File))));
        assert!(!is_captions_running(Some((Page::Dictation, Activity::Mic))));
        assert!(!is_captions_running(None));
    }

    #[test]
    fn mic_poll_interval_backs_off_when_backgrounded() {
        assert_eq!(mic_poll_interval(true), MIC_POLL_FOREGROUND);
        assert_eq!(mic_poll_interval(false), MIC_POLL_BACKGROUND);
        assert!(mic_poll_interval(false) > mic_poll_interval(true));
    }

    #[test]
    fn idle_reclaim_skips_when_exiting_or_busy() {
        assert!(should_idle_reclaim(false, false, false));
        assert!(!should_idle_reclaim(true, false, false));
        assert!(!should_idle_reclaim(false, true, false));
        assert!(!should_idle_reclaim(false, false, true));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_instance_lock_prevents_duplicate_instances() {
        use super::{acquire_macos_instance_lock_in, release_macos_instance_lock_from};

        let dir = std::env::temp_dir().join(format!(
            "sayit-macos-lock-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let first_slot = std::sync::Mutex::new(None);
        let second_slot = std::sync::Mutex::new(None);
        assert!(acquire_macos_instance_lock_in(&dir, &first_slot).is_ok());
        assert!(first_slot.lock().unwrap().is_some());
        assert!(acquire_macos_instance_lock_in(&dir, &first_slot).is_ok());
        assert!(acquire_macos_instance_lock_in(&dir, &second_slot).is_err());
        assert!(second_slot.lock().unwrap().is_none());
        release_macos_instance_lock_from(&first_slot);
        assert!(first_slot.lock().unwrap().is_none());
        assert!(acquire_macos_instance_lock_in(&dir, &second_slot).is_ok());
        release_macos_instance_lock_from(&second_slot);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_webview_macos_socket_name_matches_formal_only() {
        use super::is_legacy_webview_macos_socket_name;

        assert!(is_legacy_webview_macos_socket_name("com_henjicc_sayit_si.sock"));
        assert!(is_legacy_webview_macos_socket_name("com_henjicc_sayit_2_2_si.sock"));
        assert!(!is_legacy_webview_macos_socket_name(
            "com_henjicc_sayit_nshbeta_si.sock"
        ));
        assert!(!is_legacy_webview_macos_socket_name("com_henjicc_other_si.sock"));
        assert!(!is_legacy_webview_macos_socket_name("com_henjicc_sayit.sock"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn legacy_webview_macos_socket_probe_detects_live_listener_and_ignores_stale_file() {
        use super::has_active_legacy_webview_socket_in;
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "sayit-si-probe-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("com_henjicc_sayit_si.sock");
        assert!(!has_active_legacy_webview_socket_in(&dir));

        let listener = UnixListener::bind(&sock).unwrap();
        assert!(has_active_legacy_webview_socket_in(&dir));
        drop(listener);

        // 残留死套接字文件无法连接，应视为未运行而非阻塞启动。
        assert!(sock.exists());
        assert!(!has_active_legacy_webview_socket_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn macos_activate_args_forward_sayit_files_and_support_beta_bundle() {
        use super::{macos_activate_open_args, parse_legacy_bridge_payload};
        use std::ffi::OsString;
        use std::path::{Path, PathBuf};

        let files = vec![PathBuf::from("/tmp/demo.sayit")];
        let formal_exe = Path::new("/Applications/SayIt.app/Contents/MacOS/SayIt");
        assert_eq!(
            macos_activate_open_args(Some(formal_exe), false, "com.henjicc.sayit", &files),
            vec![
                OsString::from("-b"),
                OsString::from("com.henjicc.sayit"),
                OsString::from("/tmp/demo.sayit"),
            ]
        );
        let beta_exe = Path::new("/Applications/SayItBeta.app/Contents/MacOS/SayItBeta");
        assert_eq!(
            macos_activate_open_args(Some(beta_exe), true, "com.henjicc.sayit.nshbeta", &files),
            vec![
                OsString::from("-a"),
                OsString::from("/Applications/SayItBeta.app"),
                OsString::from("/tmp/demo.sayit"),
            ]
        );
        assert_eq!(
            macos_activate_open_args(
                Some(Path::new("/usr/local/bin/sayit")),
                true,
                "com.henjicc.sayit.nshbeta",
                &[],
            ),
            vec![
                OsString::from("-b"),
                OsString::from("com.henjicc.sayit.nshbeta"),
            ]
        );

        assert_eq!(parse_legacy_bridge_payload(&[0xFF]), None);
        assert_eq!(
            parse_legacy_bridge_payload(b"/tmp/work\0\0/Applications/SayIt.app/Contents/MacOS/SayIt\0plugin.sayit"),
            Some((vec!["plugin.sayit".to_owned()], "/tmp/work".to_owned()))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_legacy_bridge_socket_binds_receives_rejects_live_and_cleans_up() {
        use super::{
            LEGACY_WEBVIEW_MACOS_SOCKET_NAME, LegacyBridgeBindError,
            bind_macos_legacy_bridge_socket_in, stop_macos_legacy_bridge_socket_in,
        };
        use std::io::Write;
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!(
            "sayit-si-bridge-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join(LEGACY_WEBVIEW_MACOS_SOCKET_NAME);

        // 先构造僵尸套接字文件，确认绑定前会自动清理并成功监听。
        let stale = UnixListener::bind(&sock).unwrap();
        drop(stale);
        assert!(sock.exists());

        let slot = std::sync::Mutex::new(None);
        let (tx, rx) = std::sync::mpsc::channel();
        bind_macos_legacy_bridge_socket_in(&dir, &slot, move |launch| {
            let _ = tx.send(launch);
        })
        .expect("bind bridge socket after stale cleanup");
        assert!(sock.exists());

        // 活跃监听期间不允许其他槽位覆盖并误删正在监听的套接字。
        let second_slot = std::sync::Mutex::new(None);
        assert_eq!(
            bind_macos_legacy_bridge_socket_in(&dir, &second_slot, |_| {}),
            Err(LegacyBridgeBindError::AlreadyActive)
        );
        assert!(sock.exists());

        // 只读探测字节 0xFF 不触发唤醒回调；旧版单实例载荷会触发唤醒并解析参数与目录。
        let mut probe = UnixStream::connect(&sock).unwrap();
        probe.write_all(&[0xFF]).unwrap();
        drop(probe);
        let mut legacy = UnixStream::connect(&sock).unwrap();
        legacy
            .write_all(b"/tmp/cwd\0\0/Applications/SayIt.app/Contents/MacOS/SayIt\0demo.sayit")
            .unwrap();
        drop(legacy);
        let launch = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive legacy launch");
        assert_eq!(launch.cwd, "/tmp/cwd");
        assert_eq!(launch.args, vec!["demo.sayit".to_owned()]);

        // 释放后同步删除自己创建的套接字文件，且重复调用幂等。
        stop_macos_legacy_bridge_socket_in(&slot);
        assert!(!sock.exists());
        stop_macos_legacy_bridge_socket_in(&slot);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_attributes_preserve_native_caption_buttons_and_map_backdrop() {
        let base = studio_attributes();
        assert_ne!(base.transparent, Some(true));
        assert_eq!(base.title_bar.map(|t| t.style), Some(TitleBarStyle::Hidden));
        assert_eq!(base.backdrop, Some(Backdrop::None));

        let glass = studio_attributes_for(true, "popover");
        assert_ne!(glass.transparent, Some(true));
        assert_eq!(glass.backdrop, Some(Backdrop::Popover));
        assert_eq!(
            studio_attributes_for(true, "sidebar").backdrop,
            Some(Backdrop::Sidebar)
        );
        assert_eq!(
            studio_attributes_for(true, "underWindow").backdrop,
            Some(Backdrop::Window)
        );
    }
}
