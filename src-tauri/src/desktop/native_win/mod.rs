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
pub(crate) mod d2d;
mod gpu;
pub(crate) mod host;
#[cfg(test)]
pub(crate) mod indicator;
#[cfg(test)]
pub(crate) mod orb;
#[cfg(test)]
pub(crate) mod orb_menu;
pub(crate) mod spout;
#[cfg(test)]
pub(crate) mod subtitle;
mod surface;
pub(crate) use surface::OverlaySurface;
#[cfg(test)]
mod snapshot;

mod graphics;
pub(crate) use graphics::*;
const PRESERVE_ACTIVE_SENDER: bool = false;
const SPOUT_SENDER_NAME: &str = "SayIt Live Captions";
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::WM_USER;

/// 命令入队后投递给共享 UI 线程消息窗的唤醒消息。
pub(crate) const WM_COMMAND_QUEUED: u32 = WM_USER + 0x0101;

/// 共享高精度帧节拍投递给窗口的普通优先级用户消息（区别于最低优先级的 WM_TIMER，
/// 不会被连续 WM_MOUSEMOVE / WM_MOUSEWHEEL 饿死导致掉帧）。
pub(crate) const WM_FRAME_TICK: u32 = WM_USER + 0x0102;

/// 请求共享 UI 线程在无动画时立即回收闲置渲染目标、DIB 与隐藏 GPU 设备。
pub(crate) const WM_IDLE_TRIM: u32 = WM_USER + 0x0103;

/// 悬浮窗动画计时的唯一时钟入口：生产恒为 `Instant::now()`；测试线程可用
/// `test_seams::set_now` 固定当前时刻，让动画只随注入的帧时刻推进。
pub(crate) fn overlay_now() -> Instant {
    #[cfg(test)]
    if let Some(now) = test_seams::now() {
        return now;
    }
    Instant::now()
}

/// 建窗时使用的系统 DPI；测试线程的 DPI 覆盖同样作用于此，保证首次布局与渲染一致。
pub(crate) fn system_dpi() -> u32 {
    #[cfg(test)]
    if let Some(dpi) = test_seams::dpi() {
        return dpi;
    }
    unsafe { GetDpiForSystem() }
}

/// 窗口当前 DPI，失败时退回系统 DPI。
pub(crate) fn window_dpi(hwnd: HWND) -> u32 {
    #[cfg(test)]
    if let Some(dpi) = test_seams::dpi() {
        return dpi;
    }
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            GetDpiForSystem()
        } else {
            dpi
        }
    }
}

/// 悬浮窗的动画不能排在后台工作后面：听写期间往往同时在跑本地 ASR/OCR/截图推理，
/// 提高到 HIGHEST 确保每帧 <1ms 的绘制与节拍不被后台线程池挤掉帧，且空闲时阻塞不占 CPU。
pub(crate) fn raise_overlay_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    if let Err(error) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) } {
        eprintln!("[native-overlay] 调高绘制线程优先级失败：{error}");
    }
}

/// 只服务测试的接缝：时钟、DPI 与离屏上屏开关。全部是线程局部的——窗口属于
/// 创建它的测试线程，并行测试互不干扰；未设置时一律走生产路径。
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
        static DPI: Cell<Option<u32>> = const { Cell::new(None) };
        static OFFSCREEN: Cell<bool> = const { Cell::new(false) };
    }

    /// 离屏模式下一帧本应交给 UpdateLayeredWindow 的参数（物理像素）。
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Presented {
        pub(crate) x: i32,
        pub(crate) y: i32,
        pub(crate) width: i32,
        pub(crate) height: i32,
        pub(crate) alpha: u8,
        /// 出这一帧的渲染尝试序号（从 1 开始）。
        pub(crate) frame: u64,
    }

    /// 截取结果：上屏参数 + 顶向下、预乘 alpha 的 BGRA 像素。
    pub(crate) struct Capture {
        pub(crate) presented: Presented,
        /// 截取时渲染面累计的渲染尝试次数；大于 `presented.frame` 表示之后的渲染失败了，
        /// 像素是旧帧。
        pub(crate) rendered: u64,
        pub(crate) pixels: Vec<u8>,
    }

    pub(crate) fn now() -> Option<Instant> {
        NOW.with(Cell::get)
    }

    pub(crate) fn set_now(now: Instant) {
        NOW.with(|cell| cell.set(Some(now)));
    }

    pub(crate) fn dpi() -> Option<u32> {
        DPI.with(Cell::get)
    }

    pub(crate) fn offscreen() -> bool {
        OFFSCREEN.with(Cell::get)
    }

    /// 当前线程进入离屏模式并固定 DPI；时钟保持真实时间，直到调用 `set_now`。
    /// 必须在建窗之前创建，离开作用域时恢复全部接缝。
    pub(crate) struct OffscreenGuard(());

    impl OffscreenGuard {
        pub(crate) fn new(dpi: u32) -> Self {
            NOW.with(|cell| cell.set(None));
            DPI.with(|cell| cell.set(Some(dpi)));
            OFFSCREEN.with(|cell| cell.set(true));
            Self(())
        }
    }

    impl Drop for OffscreenGuard {
        fn drop(&mut self) {
            NOW.with(|cell| cell.set(None));
            DPI.with(|cell| cell.set(None));
            OFFSCREEN.with(|cell| cell.set(false));
        }
    }
}
