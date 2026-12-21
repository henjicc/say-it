//! Linux 原生平台能力：KDE Wayland（KWin 脚本 / KGlobalAccel / fake input / ScreenShot2）与 X11 兜底。
#![cfg(target_os = "linux")]

pub(crate) mod clipboard;
pub(crate) mod hotkey;
pub(crate) mod input;
pub(crate) mod kwin;
pub(crate) mod portal;
pub(crate) mod portal_hotkey;
pub(crate) mod portal_input;
pub(crate) mod wlr;

/// 应用启动时调用：在 KDE Wayland 会话中挂上 KWin 状态桥接服务与脚本。
pub(crate) fn start() {
    if let Err(error) = kwin::start() {
        eprintln!("[kwin] 启动 KWin 桥接失败: {error}");
    }
}

/// 当前合成器没有可用的活动窗口桥接（如 GNOME Wayland）时，听写结果可经 portal 直接输入当前焦点。
pub(crate) fn supports_targetless_injection() -> bool {
    input::is_wayland_session()
        && !kwin::available()
        && wlr::snapshot().is_none()
        && portal::interface_available("org.freedesktop.portal.RemoteDesktop")
}

/// 应用退出时调用：注销全局快捷键、通知 KWin 卸载脚本并清理临时文件。
pub(crate) fn shutdown() {
    hotkey::clear_all();
    portal_hotkey::shutdown();
    kwin::shutdown();
}
