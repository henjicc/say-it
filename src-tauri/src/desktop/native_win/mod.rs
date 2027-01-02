//! Windows 原生分层窗口的共享基础设施。
//!
//! 全部原生悬浮窗共用唯一一条高优先级 Win32 UI 线程与一套 Direct2D/DirectWrite
//! 共享图形资源；本模块只承载与业务无关的部分，窗口样式取自各窗口的 `OverlaySpec`，
//! 绘制内容与鼠标交互在 overlay-core 的模型里。

#![cfg(windows)]

#[cfg(test)]
pub(crate) mod answer;
#[cfg(test)]
pub(crate) mod candidate;
mod platform;
pub(crate) use platform::*;
#[cfg(test)]
pub(crate) mod indicator;
#[cfg(test)]
pub(crate) mod orb;
#[cfg(test)]
pub(crate) mod orb_menu;
#[cfg(test)]
mod snapshot;
pub(crate) mod spout;
#[cfg(test)]
pub(crate) mod subtitle;

fn preserve_active_sender() -> bool {
    false
}
fn spout_sender_name() -> &'static str {
    "SayIt Live Captions"
}
