//! Linux 剪贴板访问：
//! - Wayland 下优先 `wl-paste` / `wl-copy`（xdg-desktop-portal 之后的标准 Wayland 剪贴板工具，
//!   GNOME 上不依赖 XWayland 桥接也能读写原生剪贴板）；
//! - 未安装 wl-clipboard 或命令失败时回退 arboard（Wayland data-control / X11）。

use std::io::Write;
use std::process::{Command, Stdio};

fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn wl_paste() -> Option<String> {
    if !on_wayland() {
        return None;
    }
    let output = Command::new("wl-paste")
        .args(["--no-newline"])
        .output()
        .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

fn wl_copy(text: &str) -> Option<Result<(), String>> {
    if !on_wayland() {
        return None;
    }
    let mut child = match Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => return Some(Err(format!("启动 wl-copy 失败：{error}"))),
    };
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(error) = stdin.write_all(text.as_bytes()) {
            return Some(Err(format!("写入 wl-copy 失败：{error}")));
        }
    }
    match child.wait() {
        Ok(status) if status.success() => Some(Ok(())),
        Ok(status) => Some(Err(format!("wl-copy 退出异常：{status}"))),
        Err(error) => Some(Err(format!("等待 wl-copy 失败：{error}"))),
    }
}

pub(crate) fn read_text() -> Result<Option<String>, String> {
    if let Some(text) = wl_paste() {
        return Ok(Some(text));
    }
    match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
        Ok(text) => Ok(Some(text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(error) => Err(format!("读取剪贴板失败：{error}")),
    }
}

pub(crate) fn write_text(text: &str) -> Result<(), String> {
    if let Some(result) = wl_copy(text) {
        if result.is_ok() {
            return Ok(());
        }
    }
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("打开剪贴板失败：{error}"))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|error| format!("写入剪贴板失败：{error}"))
}

pub(crate) fn clear() -> Result<(), String> {
    if on_wayland() {
        if let Ok(status) = Command::new("wl-copy")
            .arg("--clear")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            if status.success() {
                return Ok(());
            }
        }
    }
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("打开剪贴板失败：{error}"))?;
    clipboard
        .clear()
        .map_err(|error| format!("清空剪贴板失败：{error}"))
}
