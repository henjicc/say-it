//! Win32 消息先生成有序副作用，再释放状态借用执行；系统拖拽可进入嵌套消息循环。
use super::d2d::{D2dCanvas, D2dResources, DWriteText};
use super::gpu::GpuSurface;
use super::{
    create_d2d_factory, overlay_now, system_dpi, window_dpi, OverlaySurface, OverlayThread,
    WM_FRAME_TICK,
};
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::Look;
use sayit_overlay_core::spec::{OverlaySpec, Placement};
use sayit_overlay_core::window::*;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_CLASS_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::ID2D1Factory;
use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    TIMER_ALL_ACCESS,
};

#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerExW(
        timer_attributes: *const std::ffi::c_void,
        timer_name: PCWSTR,
        flags: u32,
        desired_access: u32,
    ) -> HANDLE;
}
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow,
    ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, IME_COMPOSITION_STRING,
    ISC_SHOWUICOMPOSITIONWINDOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW,
    GetWindowRect, LoadCursorW, PostMessageW, RegisterClassW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWLP_USERDATA, GWL_EXSTYLE, HTCAPTION, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM,
    IDC_SIZEALL, SPI_GETWHEELSCROLLLINES, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WHEEL_DELTA,
    WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_DPICHANGED, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCLBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

pub(crate) const FRAME_TIMER: usize = 1;
/// 高精度节拍周期上下限：60Hz 保底（16.67ms），高刷屏上限 120Hz（8.33ms），兼顾顺滑度与低 CPU 占用。
const MAX_FRAME_PERIOD: Duration = Duration::from_nanos(16_666_667);
const MIN_FRAME_PERIOD: Duration = Duration::from_nanos(8_333_333);
// windows crate 将此常量放在未启用的 UI_Controls 特性中，值来自 winuser.h。
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

type Model<W> = <W as OverlaySpec>::Model<DWriteText>;
type Command<W> = <W as OverlaySpec>::Command;
type Action<W> = <W as OverlaySpec>::Action;
type Pointer<W> = <Model<W> as OverlayModel<DWriteText>>::Pointer;

struct Host<W: OverlaySpec> {
    model: Model<W>,
    /// WM_CHAR 逐个送来 UTF-16 码元；高代理项先存着，等低代理项到了再拼成一个字。
    high_surrogate: Option<u16>,
    pointer: Pointer<W>,
    text: DWriteText,
    d2d: ID2D1Factory,
    resources: D2dResources,
    surface: OverlaySurface,
    /// 自上次完整重绘以来是否发生过非帧时钟状态变化；为 false 且模型处于静态过渡时直接零重绘上屏。
    surface_dirty: bool,
    /// 最近一帧光栅化与上屏耗时（微秒），仅在触发 frameStall 诊断事件时上报，用于定位卡顿阶段。
    last_draw_us: u64,
    last_present_us: u64,
    clock: FrameClock,
    pacer: Option<PacerHandle>,
}

/// 非阻塞读取 DWM 当前显示刷新周期（不调用会随 GPU/Vulkan 计算阻塞的 `DwmFlush`），
/// 锁定在 `[8.33ms, 16.67ms]`（120Hz..60Hz）之间。
fn display_frame_period() -> Duration {
    let mut info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    if unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.is_ok()
        && info.rateRefresh.uiNumerator > 0
        && info.rateRefresh.uiDenominator > 0
    {
        let nanos =
            (1_000_000_000u128 * u128::from(info.rateRefresh.uiDenominator))
                / u128::from(info.rateRefresh.uiNumerator);
        let clamped = nanos.clamp(
            MIN_FRAME_PERIOD.as_nanos(),
            MAX_FRAME_PERIOD.as_nanos(),
        ) as u64;
        return Duration::from_nanos(clamped);
    }
    MAX_FRAME_PERIOD
}

struct HighResTimer(HANDLE);
impl HighResTimer {
    fn create() -> Option<Self> {
        unsafe {
            let mut handle = CreateWaitableTimerExW(
                std::ptr::null(),
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            );
            if handle.is_invalid() {
                handle = CreateWaitableTimerExW(
                    std::ptr::null(),
                    PCWSTR::null(),
                    0,
                    TIMER_ALL_ACCESS.0,
                );
            }
            (!handle.is_invalid()).then_some(Self(handle))
        }
    }
    fn wait_until(&self, deadline: Instant) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        // 负值表示相对当前时刻的 100ns 单位时长。
        let due_100ns = -((remaining.as_nanos() / 100).max(1) as i64);
        unsafe {
            if SetWaitableTimer(self.0, &due_100ns, 0, None, None, false).is_ok() {
                let _ = WaitForSingleObject(self.0, INFINITE);
            } else {
                std::thread::sleep(remaining);
            }
        }
    }
}
impl Drop for HighResTimer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// 进程级共享高精度帧节拍：所有原生悬浮窗共用唯一一条高精度可等待定时器线程（空闲时 park 零占用），
/// 通过非阻塞 `DwmGetCompositionTimingInfo` 对齐显示器刷新周期，彻底消除 `DwmFlush` 在本地 Vulkan
/// 推理或高负载 GPU 场景下阻塞 200~390ms 导致的掉帧，同时通过普通优先级 `WM_FRAME_TICK` 杜绝 `WM_TIMER` 饿死。
struct PacerSlot {
    hwnd: isize,
    active: AtomicBool,
    pending: AtomicBool,
}
struct SharedFramePacer {
    slots: Arc<Mutex<Vec<Arc<PacerSlot>>>>,
    thread: std::thread::Thread,
}
fn shared_pacer() -> Option<&'static SharedFramePacer> {
    static PACER: OnceLock<Option<SharedFramePacer>> = OnceLock::new();
    PACER
        .get_or_init(|| {
            let slots: Arc<Mutex<Vec<Arc<PacerSlot>>>> = Arc::new(Mutex::new(Vec::new()));
            let worker_slots = slots.clone();
            let handle = std::thread::Builder::new()
                .name("sayit-overlay-pacer".to_string())
                .spawn(move || {
                    super::raise_overlay_thread_priority();
                    let timer = HighResTimer::create();
                    let mut next_tick: Option<Instant> = None;
                    let mut period = display_frame_period();
                    let mut ticks_since_refresh: u32 = 0;
                    loop {
                        let any_active = {
                            let guard = worker_slots.lock().unwrap_or_else(|e| e.into_inner());
                            guard.iter().any(|slot| slot.active.load(Ordering::Acquire))
                        };
                        if !any_active {
                            next_tick = None;
                            std::thread::park();
                            continue;
                        }
                        ticks_since_refresh = ticks_since_refresh.wrapping_add(1);
                        if next_tick.is_none() || ticks_since_refresh >= 120 {
                            period = display_frame_period();
                            ticks_since_refresh = 0;
                        }
                        let now = Instant::now();
                        let target = match next_tick {
                            Some(prev) => {
                                let stepped = prev + period;
                                if stepped > now {
                                    stepped
                                } else {
                                    now + period
                                }
                            }
                            None => now + period,
                        };
                        next_tick = Some(target);
                        if let Some(timer) = &timer {
                            timer.wait_until(target);
                        } else {
                            let remaining = target.saturating_duration_since(Instant::now());
                            if !remaining.is_zero() {
                                std::thread::sleep(remaining);
                            }
                        }
                        let targets: Vec<Arc<PacerSlot>> = {
                            let guard = worker_slots.lock().unwrap_or_else(|e| e.into_inner());
                            guard
                                .iter()
                                .filter(|slot| slot.active.load(Ordering::Acquire))
                                .cloned()
                                .collect()
                        };
                        for slot in targets {
                            if slot.active.load(Ordering::Acquire)
                                && !slot.pending.swap(true, Ordering::AcqRel)
                            {
                                let posted = unsafe {
                                    PostMessageW(
                                        HWND(slot.hwnd as *mut _),
                                        WM_FRAME_TICK,
                                        WPARAM(0),
                                        LPARAM(0),
                                    )
                                };
                                if posted.is_err() {
                                    slot.pending.store(false, Ordering::Release);
                                }
                            }
                        }
                    }
                })
                .map_err(|error| eprintln!("[native-overlay] 共享帧节拍线程启动失败：{error}"))
                .ok()?;
            Some(SharedFramePacer {
                slots,
                thread: handle.thread().clone(),
            })
        })
        .as_ref()
}

struct PacerHandle {
    slot: Arc<PacerSlot>,
}
impl PacerHandle {
    fn register(hwnd: HWND) -> Option<Self> {
        let pacer = shared_pacer()?;
        let slot = Arc::new(PacerSlot {
            hwnd: hwnd.0 as isize,
            active: AtomicBool::new(false),
            pending: AtomicBool::new(false),
        });
        let mut guard = pacer.slots.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(slot.clone());
        Some(Self { slot })
    }
    fn set_active(&self, active: bool) {
        self.slot.active.store(active, Ordering::Release);
        if active {
            if let Some(pacer) = shared_pacer() {
                pacer.thread.unpark();
            }
        }
    }
    fn frame_delivered(&self) {
        self.slot.pending.store(false, Ordering::Release);
    }
}
impl Drop for PacerHandle {
    fn drop(&mut self) {
        self.slot.active.store(false, Ordering::Release);
        if let Some(pacer) = shared_pacer() {
            let mut guard = pacer.slots.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|s| !Arc::ptr_eq(s, &self.slot));
        }
    }
}

/// 仅用于不调用窗口系统的闭包；返回值必须拥有全部数据，不能把借用带到副作用中。
fn with_state<W: OverlaySpec, R>(hwnd: HWND, f: impl FnOnce(&mut Host<W>) -> R) -> Option<R> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<Host<W>>;
    if ptr.is_null() {
        None
    } else {
        Some(f(&mut unsafe { &*ptr }.borrow_mut()))
    }
}

enum HostMessage<C> {
    Command(C),
    SetLook(Look),
}

struct ThreadEntry {
    channel: Box<dyn Any + Send + Sync>,
    set_look: Box<dyn Fn(Look) + Send + Sync>,
}

type Threads = Mutex<HashMap<TypeId, ThreadEntry>>;
/// 每个窗口声明一条窗口线程；条目为 None 表示线程启动失败，之后的命令静默丢弃。
fn threads() -> &'static Threads {
    static THREADS: OnceLock<Threads> = OnceLock::new();
    THREADS.get_or_init(Default::default)
}

fn look_store() -> &'static Mutex<Look> {
    static CURRENT_LOOK: OnceLock<Mutex<Look>> = OnceLock::new();
    CURRENT_LOOK.get_or_init(|| Mutex::new(Look::WINDOWS_LEGACY))
}

fn current_look() -> Look {
    *look_store().lock().expect("overlay look poisoned")
}

/// 更新全部 Windows 原生悬浮窗的明暗与强调色外观。
pub(crate) fn set_look(look: Look) {
    *look_store().lock().expect("overlay look poisoned") = look;
    let threads = threads().lock().expect("overlay thread registry poisoned");
    for entry in threads.values() {
        (entry.set_look)(look);
    }
}

fn send<W: OverlaySpec>(entry: &ThreadEntry, command: Command<W>) {
    if let Some(thread) = entry
        .channel
        .downcast_ref::<Option<OverlayThread<HostMessage<Command<W>>>>>()
        .and_then(Option::as_ref)
    {
        thread.post(HostMessage::Command(command));
    }
}
/// 第一条命令创建窗口线程与窗口。
pub(crate) fn post<W: OverlaySpec>(command: Command<W>) {
    let mut threads = threads().lock().expect("overlay thread registry poisoned");
    let entry = threads.entry(TypeId::of::<W>()).or_insert_with(|| {
        let thread = OverlayThread::start(W::NAME, create_window::<W>, dispatch_batch::<W>)
            .map_err(|error| eprintln!("[{}] {error}", W::NAME))
            .ok();
        let look_sender = thread.as_ref().map(|thread| thread.clone_sender());
        ThreadEntry {
            channel: Box::new(thread),
            set_look: Box::new(move |look| {
                if let Some(sender) = &look_sender {
                    sender.post(HostMessage::SetLook(look));
                }
            }),
        }
    });
    send::<W>(entry, command);
}
/// 只在窗口线程已经存在时投递。
pub(crate) fn post_if_started<W: OverlaySpec>(command: Command<W>) {
    let threads = threads().lock().expect("overlay thread registry poisoned");
    if let Some(entry) = threads.get(&TypeId::of::<W>()) {
        send::<W>(entry, command);
    }
}
pub(crate) fn started<W: OverlaySpec>() -> bool {
    threads()
        .lock()
        .expect("overlay thread registry poisoned")
        .get(&TypeId::of::<W>())
        .and_then(|entry| entry.channel.downcast_ref::<Option<OverlayThread<HostMessage<Command<W>>>>>())
        .is_some_and(Option::is_some)
}

/// 合并同一批队列命令里的冗余重绘：两次 `Redraw` 之间只要没有越过隐藏、聚焦、拖拽或回调屏障，
/// 前一次中间态重绘即可跳过，避免突发命令在一毫秒内连续触发多次完整 D2D 光栅化。
fn coalesce_redraws<A>(ops: Ops<A>) -> Ops<A> {
    let mut keep = vec![true; ops.len()];
    let mut pending_redraw: Option<usize> = None;
    for (idx, op) in ops.iter().enumerate() {
        match op {
            WindowOp::Redraw => {
                if let Some(prev) = pending_redraw {
                    keep[prev] = false;
                }
                pending_redraw = Some(idx);
            }
            WindowOp::Hide
            | WindowOp::Focus
            | WindowOp::BeginSystemDrag
            | WindowOp::Action(_) => {
                pending_redraw = None;
            }
            _ => {}
        }
    }
    ops.into_iter()
        .zip(keep)
        .filter_map(|(op, k)| k.then_some(op))
        .collect()
}

fn dispatch_batch<W: OverlaySpec>(hwnd: HWND, messages: Vec<HostMessage<Command<W>>>) {
    let now = overlay_now();
    let dpi = window_dpi(hwnd);
    let area = placement_area(W::PLACEMENT);
    let ops = with_state::<W, _>(hwnd, |state| {
        state.surface_dirty = true;
        let cx = Cx {
            now,
            dpi,
            area,
            text: &state.text,
        };
        let mut combined = Vec::new();
        for message in messages {
            let step = match message {
                HostMessage::Command(command) => state.model.apply(command, &cx),
                HostMessage::SetLook(look) => state.model.set_look(&look),
            };
            combined.extend(step);
        }
        coalesce_redraws(combined)
    })
    .unwrap_or_default();
    execute::<W>(hwnd, ops, now, Some((dpi, area)));
    finish::<W>(hwnd, now);
}

fn update_inner<W: OverlaySpec>(
    hwnd: HWND,
    now: Instant,
    mark_dirty: bool,
    f: impl FnOnce(&mut Model<W>, &Cx<'_, DWriteText>) -> Ops<Action<W>>,
) {
    let dpi = window_dpi(hwnd);
    let area = placement_area(W::PLACEMENT);
    let ops = with_state::<W, _>(hwnd, |state| {
        if mark_dirty {
            state.surface_dirty = true;
        }
        f(
            &mut state.model,
            &Cx {
                now,
                dpi,
                area,
                text: &state.text,
            },
        )
    })
    .unwrap_or_default();
    execute::<W>(hwnd, ops, now, Some((dpi, area)));
    finish::<W>(hwnd, now);
}
fn update<W: OverlaySpec>(
    hwnd: HWND,
    now: Instant,
    f: impl FnOnce(&mut Model<W>, &Cx<'_, DWriteText>) -> Ops<Action<W>>,
) {
    update_inner::<W>(hwnd, now, true, f);
}
#[cfg(test)]
pub(crate) fn apply<W: OverlaySpec>(hwnd: HWND, command: Command<W>) {
    update::<W>(hwnd, overlay_now(), |model, cx| model.apply(command, cx));
}
fn window_event<W: OverlaySpec>(hwnd: HWND, event: WindowEvent, now: Instant) {
    update::<W>(hwnd, now, |model, cx| model.window_event(event, cx));
}
fn sync_timer<W: OverlaySpec>(hwnd: HWND, now: Instant) {
    with_state::<W, _>(hwnd, |state| {
        let Some(active) = state.clock.sync(state.model.wants_frames(now)) else {
            return;
        };
        if active && state.pacer.is_none() {
            state.pacer = PacerHandle::register(hwnd);
        }
        if let Some(pacer) = &state.pacer {
            pacer.set_active(active);
        }
    });
}
fn finish<W: OverlaySpec>(hwnd: HWND, now: Instant) {
    sync_timer::<W>(hwnd, now);
}
fn redraw<W: OverlaySpec>(hwnd: HWND, now: Instant, cached_layout: Option<(u32, PxRect)>) {
    let (dpi, area) = cached_layout.unwrap_or_else(|| (window_dpi(hwnd), placement_area(W::PLACEMENT)));
    let draw_started = Instant::now();
    let presentation = with_state::<W, _>(hwnd, |state| {
        let cx = Cx {
            now,
            dpi,
            area,
            text: &state.text,
        };
        let frame = state.model.prepare_frame(&cx)?;
        let alpha = (frame.alpha * 255.0).round() as u8;
        if !state.surface_dirty && state.model.is_static_transition() {
            if let Some(cached) = state.surface.present_cached(
                frame.bounds.x,
                frame.bounds.y,
                frame.bounds.width,
                frame.bounds.height,
                alpha,
            ) {
                state.last_draw_us = 0;
                return cached;
            }
        }
        let dirty = state.model.dirty_bounds();
        let presented = state.surface.draw_frame(
            &state.d2d,
            frame.dpi,
            frame.bounds.x,
            frame.bounds.y,
            frame.bounds.width,
            frame.bounds.height,
            alpha,
            dirty,
            W::NAME,
            |target, brush, tint_brushes| {
                let mut canvas = D2dCanvas::new(
                    target,
                    brush,
                    tint_brushes,
                    &state.text,
                    &state.d2d,
                    &mut state.resources,
                    frame.dpi,
                );
                state.model.draw(&mut canvas, now);
            },
        );
        #[cfg(test)]
        let drew = presented.is_some() || super::test_seams::offscreen();
        #[cfg(not(test))]
        let drew = presented.is_some();
        if drew {
            state.surface_dirty = false;
        }
        state.last_draw_us = draw_started.elapsed().as_micros() as u64;
        presented
    })
    .flatten();
    // Presentation 拥有当帧缓冲；ShowWindow/ULW 重入时窗口状态已可重新借用。
    if let Some(presentation) = presentation {
        let present_started = Instant::now();
        presentation.present(W::NAME);
        let present_us = present_started.elapsed().as_micros() as u64;
        with_state::<W, _>(hwnd, |state| {
            state.last_present_us = present_us;
        });
    }
}
fn execute<W: OverlaySpec>(
    hwnd: HWND,
    ops: Ops<Action<W>>,
    now: Instant,
    cached_layout: Option<(u32, PxRect)>,
) {
    let last_redraw = ops
        .iter()
        .rposition(|op| matches!(op, WindowOp::Redraw));
    for (idx, op) in ops.into_iter().enumerate() {
        match op {
            WindowOp::Redraw => redraw::<W>(hwnd, now, cached_layout),
            WindowOp::Hide => {
                with_state::<W, _>(hwnd, |state| {
                    state.surface.mark_hidden();
                    state.surface_dirty = true;
                });
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            WindowOp::RaiseTopmost => unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            },
            WindowOp::SetBounds(bounds) => {
                with_state::<W, _>(hwnd, |state| state.surface.invalidate_bounds());
                // GPU 合成窗口随后紧跟 Redraw 时，由 GpuPresentation::present 在新帧提交后
                // 原子执行 SetWindowPos + dcomp.Commit，避免旧交换链提前挪位导致 1 帧闪烁。
                let defer_to_gpu_present =
                    W::GPU_COMPOSITION && last_redraw.is_some_and(|r| r > idx);
                if !defer_to_gpu_present {
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            bounds.x,
                            bounds.y,
                            bounds.width,
                            bounds.height,
                            SWP_NOACTIVATE,
                        );
                    }
                }
            }
            WindowOp::MoveTo { x, y } => {
                with_state::<W, _>(hwnd, |state| state.surface.invalidate_bounds());
                unsafe {
                    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            WindowOp::SetInteractive(interactive) => unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let next = if interactive {
                    style & !(WS_EX_TRANSPARENT.0 as isize)
                } else {
                    style | (WS_EX_TRANSPARENT.0 as isize)
                };
                if next != style {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
            },
            WindowOp::TrackMouseLeave => unsafe {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            },
            WindowOp::BeginSystemDrag => {
                sync_timer::<W>(hwnd, now);
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        window_event::<W>(
                            hwnd,
                            WindowEvent::SystemDragEnded {
                                bounds: px_rect(rect),
                            },
                            overlay_now(),
                        );
                    }
                }
            }
            WindowOp::Focus => unsafe {
                if W::FOCUSABLE {
                    let _ = SetForegroundWindow(hwnd);
                    let _ = SetFocus(hwnd);
                }
            },
            WindowOp::Action(action) => W::dispatch(action),
        }
    }
}
fn key_input<W: OverlaySpec>(hwnd: HWND, input: KeyInput, now: Instant) {
    update::<W>(hwnd, now, |model, cx| model.key(input, cx));
    place_ime::<W>(hwnd);
}

/// 模型当前的输入框光标（DIP）；没有获得焦点的输入框时为 None，此时输入法用系统默认窗口。
fn ime_caret<W: OverlaySpec>(hwnd: HWND) -> Option<sayit_overlay_core::geom::Rect> {
    with_state::<W, _>(hwnd, |state| state.pointer.ime_rect(&state.model.hit())).flatten()
}

/// 把输入法的组字与候选窗口贴到输入框光标下方，候选窗不遮住光标所在行。
fn place_ime<W: OverlaySpec>(hwnd: HWND) {
    let Some(caret) = ime_caret::<W>(hwnd) else {
        return;
    };
    let scale = window_dpi(hwnd) as f32 / 96.0;
    let px = |value: f32| (value * scale).round() as i32;
    let area = RECT {
        left: px(caret.left),
        top: px(caret.top),
        right: px(caret.right),
        bottom: px(caret.bottom),
    };
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return;
        }
        let _ = ImmSetCompositionWindow(
            context,
            &COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: POINT {
                    x: area.left,
                    y: area.top,
                },
                rcArea: area,
            },
        );
        let _ = ImmSetCandidateWindow(
            context,
            &CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_EXCLUDE,
                ptCurrentPos: POINT {
                    x: area.left,
                    y: area.bottom,
                },
                rcArea: area,
            },
        );
        let _ = ImmReleaseContext(hwnd, context);
    }
}

fn composition_string(hwnd: HWND, kind: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(context, kind, None, 0);
        let text = (bytes >= 0).then(|| {
            let mut buffer = vec![0u16; bytes as usize / 2];
            ImmGetCompositionStringW(
                context,
                kind,
                Some(buffer.as_mut_ptr().cast()),
                bytes as u32,
            );
            String::from_utf16_lossy(&buffer)
        });
        let _ = ImmReleaseContext(hwnd, context);
        text
    }
}

fn composition_cursor(hwnd: HWND) -> u32 {
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return 0;
        }
        let cursor = ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0);
        let _ = ImmReleaseContext(hwnd, context);
        cursor.max(0) as u32
    }
}
fn modifiers() -> Modifiers {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    Modifiers {
        command: down(VK_CONTROL),
        shift: down(VK_SHIFT),
        alt: down(VK_MENU),
    }
}
fn key_of(code: u16, modifiers: Modifiers) -> Option<Key> {
    Some(match VIRTUAL_KEY(code) {
        VK_ESCAPE => Key::Escape,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        // 字母键的虚拟键码就是大写 ASCII；只在组合键时上报，单独按下走 WM_CHAR。
        _ if modifiers.command && (b'A' as u16..=b'Z' as u16).contains(&code) => {
            Key::Letter(char::from(code as u8))
        }
        _ => return None,
    })
}
fn wheel_lines(wparam: WPARAM) -> f32 {
    let notches = f32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as f32;
    let mut lines: u32 = 3;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(&mut lines as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    notches * lines as f32
}
fn pointer_event<W: OverlaySpec>(hwnd: HWND, event: PointerEvent, now: Instant) {
    let steps = with_state::<W, _>(hwnd, |state| state.pointer.event(event, &state.model.hit()))
        .unwrap_or_default();
    unsafe {
        match event {
            PointerEvent::LeftDown { .. } => {
                SetCapture(hwnd);
            }
            PointerEvent::LeftUp { .. } => {
                let _ = ReleaseCapture();
            }
            _ => {}
        }
    }
    for step in steps {
        match step {
            PointerStep::Op(op) => execute::<W>(hwnd, vec![op], now, None),
            PointerStep::Model(input) => update::<W>(hwnd, now, |model, cx| model.input(input, cx)),
        }
    }
    finish::<W>(hwnd, now);
}
pub(crate) fn client_point(lparam: LPARAM) -> (i32, i32) {
    ((lparam.0 as i16) as i32, ((lparam.0 >> 16) as i16) as i32)
}
fn cursor_position() -> (i32, i32) {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    (point.x, point.y)
}
fn px_rect(rect: RECT) -> PxRect {
    PxRect::new(
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    )
}
fn placement_area(placement: Placement) -> PxRect {
    match placement {
        Placement::FollowFocus => primary_area(true),
        Placement::Screen => primary_area(false),
        Placement::Free => PxRect::default(),
    }
}
fn primary_area(work: bool) -> PxRect {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            area = if work { info.rcWork } else { info.rcMonitor };
        }
    }
    px_rect(area)
}
unsafe extern "system" fn window_proc<W: OverlaySpec>(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let now = overlay_now();
    match message {
        WM_FRAME_TICK | WM_TIMER if message == WM_FRAME_TICK || wparam.0 == FRAME_TIMER => {
            let (dt, prev_draw_us, prev_present_us) = with_state::<W, _>(hwnd, |state| {
                if let Some(pacer) = &state.pacer {
                    pacer.frame_delivered();
                }
                (
                    state.clock.delta(now),
                    state.last_draw_us,
                    state.last_present_us,
                )
            })
            .unwrap_or((FIRST_FRAME_DT, 0, 0));
            // 开发者追踪靠它区分卡顿出在窗口出帧（这里），还是波形数据没送到（dictation.audioStall）。
            if dt >= crate::application::diagnostics::STALL_SECONDS {
                crate::application::diagnostics::event(
                    "debug",
                    "overlay.frameStall",
                    serde_json::json!({
                        "window": W::NAME,
                        "gapMs": (dt * 1000.0) as u64,
                        "prevDrawMs": prev_draw_us / 1000,
                        "prevPresentMs": prev_present_us / 1000,
                    }),
                );
            }
            update_inner::<W>(hwnd, now, false, |model, cx| model.on_frame(dt, cx));
        }
        WM_MOUSEMOVE => pointer_event::<W>(
            hwnd,
            PointerEvent::Move {
                client: client_point(lparam),
                screen: cursor_position(),
            },
            now,
        ),
        WM_LBUTTONDOWN => pointer_event::<W>(
            hwnd,
            PointerEvent::LeftDown {
                client: client_point(lparam),
                screen: cursor_position(),
            },
            now,
        ),
        WM_LBUTTONUP => pointer_event::<W>(
            hwnd,
            PointerEvent::LeftUp {
                client: client_point(lparam),
            },
            now,
        ),
        WM_RBUTTONUP => pointer_event::<W>(
            hwnd,
            PointerEvent::RightUp {
                client: client_point(lparam),
            },
            now,
        ),
        WM_MOUSELEAVE_MSG => pointer_event::<W>(hwnd, PointerEvent::Leave, now),
        WM_MOUSEWHEEL => {
            // 滚轮消息带的是屏幕坐标。
            let (x, y) = client_point(lparam);
            let mut point = POINT { x, y };
            let _ = ScreenToClient(hwnd, &mut point);
            let dip = sayit_overlay_core::ui::gesture::client_to_dip(
                (point.x, point.y),
                window_dpi(hwnd),
            );
            let lines = wheel_lines(wparam);
            update::<W>(hwnd, now, |model, cx| model.wheel(dip, lines, cx));
        }
        // 输入框获得焦点时自己画组字串：隐藏系统的组字窗口，只留候选窗。
        WM_IME_SETCONTEXT if ime_caret::<W>(hwnd).is_some() => {
            let lparam = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        WM_IME_STARTCOMPOSITION if ime_caret::<W>(hwnd).is_some() => place_ime::<W>(hwnd),
        WM_IME_COMPOSITION if ime_caret::<W>(hwnd).is_some() => {
            let flags = lparam.0 as u32;
            if flags & GCS_RESULTSTR.0 != 0 {
                if let Some(text) = composition_string(hwnd, GCS_RESULTSTR) {
                    key_input::<W>(hwnd, KeyInput::Text(text), now);
                }
            }
            if flags & GCS_COMPSTR.0 != 0 {
                let text = composition_string(hwnd, GCS_COMPSTR).unwrap_or_default();
                let caret = composition_cursor(hwnd);
                key_input::<W>(hwnd, KeyInput::Compose { text, caret }, now);
            }
        }
        WM_IME_ENDCOMPOSITION if ime_caret::<W>(hwnd).is_some() => key_input::<W>(
            hwnd,
            KeyInput::Compose {
                text: String::new(),
                caret: 0,
            },
            now,
        ),
        WM_SETFOCUS => window_event::<W>(hwnd, WindowEvent::Focus(true), now),
        WM_KILLFOCUS => window_event::<W>(hwnd, WindowEvent::Focus(false), now),
        WM_KEYDOWN => {
            let modifiers = modifiers();
            match key_of(wparam.0 as u16, modifiers) {
                Some(key) => key_input::<W>(hwnd, KeyInput::Down { key, modifiers }, now),
                None => return DefWindowProcW(hwnd, message, wparam, lparam),
            }
        }
        WM_CHAR => {
            let unit = wparam.0 as u16;
            let text = if (0xD800..0xDC00).contains(&unit) {
                with_state::<W, _>(hwnd, |state| state.high_surrogate = Some(unit));
                None
            } else if (0xDC00..0xE000).contains(&unit) {
                with_state::<W, _>(hwnd, |state| state.high_surrogate.take())
                    .flatten()
                    .and_then(|high| String::from_utf16(&[high, unit]).ok())
            } else {
                // 控制字符（回车、退格、Ctrl 组合）已由 WM_KEYDOWN 处理。
                char::from_u32(u32::from(unit))
                    .filter(|c| !c.is_control())
                    .map(String::from)
            };
            if let Some(text) = text {
                key_input::<W>(hwnd, KeyInput::Text(text), now);
            }
        }
        WM_CAPTURECHANGED => pointer_event::<W>(hwnd, PointerEvent::CaptureLost, now),
        WM_MOVE => {
            with_state::<W, _>(hwnd, |state| state.surface.invalidate_bounds());
            let (x, y) = client_point(lparam);
            window_event::<W>(hwnd, WindowEvent::Moved { x, y }, now);
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = if lparam.0 != 0 {
                px_rect(*(lparam.0 as *const RECT))
            } else {
                PxRect::default()
            };
            with_state::<W, _>(hwnd, |state| {
                state.surface.discard_dib();
                state.surface_dirty = true;
            });
            window_event::<W>(hwnd, WindowEvent::DpiChanged { dpi, suggested }, now);
        }
        WM_SETCURSOR if (lparam.0 & 0xffff) == HTCLIENT as isize => {
            let cursor = with_state::<W, _>(hwnd, |state| state.pointer.cursor(&state.model.hit()));
            let id = match cursor {
                Some(CursorShape::Move) => IDC_SIZEALL,
                Some(CursorShape::Hand) => IDC_HAND,
                Some(CursorShape::Text) => IDC_IBEAM,
                _ => IDC_ARROW,
            };
            if let Ok(cursor) = LoadCursorW(None, id) {
                SetCursor(cursor);
            }
            return LRESULT(1);
        }
        WM_DESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<Host<W>>;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
        }
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}
pub(crate) fn create_window<W: OverlaySpec>() -> Option<HWND> {
    let result = (|| -> Result<_, String> {
        let d2d = create_d2d_factory()?;
        let text = DWriteText::new()?;
        let dpi = system_dpi();
        let look = current_look();
        let mut model = W::model::<DWriteText>(dpi, &look);
        let area = placement_area(W::PLACEMENT);
        let bounds = model
            .prepare_frame(&Cx {
                now: overlay_now(),
                dpi,
                area,
                text: &text,
            })
            .map(|frame| frame.bounds)
            .unwrap_or_default();
        let class_name = HSTRING::from(W::NAME);
        let title = HSTRING::from(W::TITLE);
        let mut base_ex_style = WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0;
        if !W::FOCUSABLE {
            base_ex_style |= WS_EX_NOACTIVATE.0;
        }
        if W::CLICK_THROUGH {
            base_ex_style |= WS_EX_TRANSPARENT.0;
        }
        #[cfg(test)]
        let want_gpu = W::GPU_COMPOSITION && !super::test_seams::offscreen();
        #[cfg(not(test))]
        let want_gpu = W::GPU_COMPOSITION;
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc::<W>),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册窗口类失败：{:?}", GetLastError()));
            }
            let make_hwnd = |surface_style: u32| {
                CreateWindowExW(
                    WINDOW_EX_STYLE(base_ex_style | surface_style),
                    &class_name,
                    &title,
                    WS_POPUP,
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height,
                    None,
                    None,
                    instance,
                    None,
                )
            };
            let (hwnd, surface) = if want_gpu {
                match make_hwnd(WS_EX_NOREDIRECTIONBITMAP.0) {
                    Ok(gpu_hwnd) => match GpuSurface::new(gpu_hwnd, &d2d) {
                        Ok(gpu) => {
                            crate::application::diagnostics::event(
                                "info",
                                "overlay.gpuSurface",
                                serde_json::json!({ "window": W::NAME, "backend": "d3d11-d2d1-dcomp" }),
                            );
                            (gpu_hwnd, OverlaySurface::gpu(gpu))
                        }
                        Err(error) => {
                            let _ = DestroyWindow(gpu_hwnd);
                            eprintln!("[{}] GPU 合成初始化失败，回退软件分层表面：{error}", W::NAME);
                            let sw_hwnd = make_hwnd(WS_EX_LAYERED.0)
                                .map_err(|e| format!("创建窗口失败：{e}"))?;
                            (sw_hwnd, OverlaySurface::software(sw_hwnd))
                        }
                    },
                    Err(error) => {
                        eprintln!("[{}] 创建无重定向窗口失败，回退软件分层表面：{error}", W::NAME);
                        let sw_hwnd = make_hwnd(WS_EX_LAYERED.0)
                            .map_err(|e| format!("创建窗口失败：{e}"))?;
                        (sw_hwnd, OverlaySurface::software(sw_hwnd))
                    }
                }
            } else {
                let sw_hwnd =
                    make_hwnd(WS_EX_LAYERED.0).map_err(|e| format!("创建窗口失败：{e}"))?;
                (sw_hwnd, OverlaySurface::software(sw_hwnd))
            };
            let state = Box::new(RefCell::new(Host::<W> {
                model,
                high_surrogate: None,
                pointer: Default::default(),
                text,
                d2d,
                resources: Default::default(),
                surface,
                surface_dirty: true,
                last_draw_us: 0,
                last_present_us: 0,
                clock: FrameClock::new(),
                pacer: None,
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            Some(hwnd).ok_or_else(|| "创建窗口失败".to_string())
        }
    })();
    result
        .map_err(|error| eprintln!("[{}] {error}", W::NAME))
        .ok()
}

#[cfg(test)]
pub(crate) fn frame_timer_active<W: OverlaySpec>(hwnd: HWND) -> bool {
    with_state::<W, _>(hwnd, |state| state.clock.is_active()).unwrap_or(false)
}
#[cfg(test)]
pub(crate) fn with_model<W: OverlaySpec, R>(hwnd: HWND, f: impl FnOnce(&Model<W>) -> R) -> Option<R> {
    with_state::<W, _>(hwnd, |state| f(&state.model))
}
#[cfg(test)]
pub(crate) fn capture<W: OverlaySpec>(hwnd: HWND) -> Option<super::test_seams::Capture> {
    with_state::<W, _>(hwnd, |state| state.surface.capture()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayit_overlay_core::canvas::{Canvas, TextEngine};
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    #[derive(Default)]
    struct TestPointer;
    impl PointerModel for TestPointer {
        type Hit = u32;
        type Input = PointerEvent;
        type Action = usize;
        fn event(&mut self, event: PointerEvent, _: &u32) -> Vec<PointerStep<usize, PointerEvent>> {
            vec![PointerStep::Model(event)]
        }
        fn cursor(&self, _: &u32) -> CursorShape {
            CursorShape::Move
        }
    }
    #[derive(Default)]
    struct TestModel {
        events: Vec<WindowEvent>,
        pointer: Vec<PointerEvent>,
        deltas: Vec<f32>,
    }
    impl<T: TextEngine> OverlayModel<T> for TestModel {
        type Command = usize;
        type Action = usize;
        type Pointer = TestPointer;
        fn apply(&mut self, hwnd: usize, _: &Cx<'_, T>) -> Ops<usize> {
            vec![
                WindowOp::SetBounds(PxRect::new(10, 20, 100, 80)),
                WindowOp::MoveTo { x: 30, y: 40 },
                WindowOp::Action(hwnd),
            ]
        }
        fn input(&mut self, input: PointerEvent, _: &Cx<'_, T>) -> Ops<usize> {
            self.pointer.push(input);
            Vec::new()
        }
        fn window_event(&mut self, event: WindowEvent, _: &Cx<'_, T>) -> Ops<usize> {
            self.events.push(event);
            Vec::new()
        }
        fn set_look(&mut self, _: &Look) -> Ops<usize> {
            Vec::new()
        }
        fn on_frame(&mut self, dt: f32, _: &Cx<'_, T>) -> Ops<usize> {
            self.deltas.push(dt);
            Vec::new()
        }
        fn wants_frames(&self, _: Instant) -> bool {
            true
        }
        fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
            Some(FrameSpec {
                bounds: PxRect::new(0, 0, 64, 64),
                dpi: cx.dpi,
                alpha: 1.0,
            })
        }
        fn draw<C: Canvas<Text = T>>(&self, _: &mut C, _: Instant) {}
        fn hit(&self) -> u32 {
            self.events.len() as u32
        }
    }
    struct TestWindow;
    impl OverlaySpec for TestWindow {
        const NAME: &'static str = "SayItOverlayHostRegression";
        const TITLE: &'static str = "";
        const PLACEMENT: Placement = Placement::Free;
        const CLICK_THROUGH: bool = false;
        type Command = usize;
        type Action = usize;
        type Model<T: TextEngine + 'static> = TestModel;
        fn model<T: TextEngine + 'static>(_: u32, _: &Look) -> TestModel {
            TestModel::default()
        }
        fn dispatch(hwnd: usize) {
            // 动作回调同步重入窗口过程，必须能重新借用模型。
            unsafe {
                SendMessageW(HWND(hwnd as _), WM_TIMER, WPARAM(FRAME_TIMER), LPARAM(0));
            }
        }
    }
    struct TestWindowGuard(HWND);
    impl Drop for TestWindowGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    #[test]
    fn native_host_releases_state_before_reentrant_window_ops_and_actions() {
        let _seams = super::super::test_seams::OffscreenGuard::new(96);
        let window = TestWindowGuard(create_window::<TestWindow>().unwrap());
        apply::<TestWindow>(window.0, window.0 .0 as usize);
        with_state::<TestWindow, _>(window.0, |state| {
            assert_eq!(
                state.model.events,
                vec![
                    WindowEvent::Moved { x: 10, y: 20 },
                    WindowEvent::Moved { x: 30, y: 40 }
                ]
            );
            assert_eq!(state.model.deltas, vec![FIRST_FRAME_DT]);
        });
    }
    #[test]
    fn native_host_routes_pointer_dpi_move_and_cursor_messages() {
        let _seams = super::super::test_seams::OffscreenGuard::new(96);
        let window = TestWindowGuard(create_window::<TestWindow>().unwrap());
        let point = LPARAM(((7_i32 << 16) | 0xfffe) as isize);
        let bounds = RECT {
            left: -10,
            top: 5,
            right: 90,
            bottom: 85,
        };
        unsafe {
            for message in [
                WM_MOUSEMOVE,
                WM_LBUTTONDOWN,
                WM_LBUTTONUP,
                WM_RBUTTONUP,
                WM_MOUSELEAVE_MSG,
                WM_CAPTURECHANGED,
            ] {
                SendMessageW(window.0, message, WPARAM(0), point);
            }
            SendMessageW(
                window.0,
                WM_DPICHANGED,
                WPARAM(144),
                LPARAM(&bounds as *const _ as isize),
            );
            assert_eq!(
                SendMessageW(window.0, WM_SETCURSOR, WPARAM(0), LPARAM(HTCLIENT as isize)),
                LRESULT(1)
            );
        }
        with_state::<TestWindow, _>(window.0, |state| {
            assert!(matches!(
                state.model.pointer[0],
                PointerEvent::Move {
                    client: (-2, 7),
                    ..
                }
            ));
            assert!(state
                .model
                .pointer
                .contains(&PointerEvent::LeftUp { client: (-2, 7) }));
            assert!(state
                .model
                .pointer
                .contains(&PointerEvent::RightUp { client: (-2, 7) }));
            assert!(state.model.pointer.contains(&PointerEvent::Leave));
            assert!(state.model.pointer.contains(&PointerEvent::CaptureLost));
            assert_eq!(
                state.model.events.last(),
                Some(&WindowEvent::DpiChanged {
                    dpi: 144,
                    suggested: PxRect::new(-10, 5, 100, 80)
                })
            );
        });
    }

    #[test]
    fn native_host_skips_redraw_on_static_transition_and_releases_dib_on_hide() {
        use std::cell::Cell;

        #[derive(Default)]
        struct StaticFadeModel {
            visible: bool,
            alpha: f32,
            draws: Cell<usize>,
        }
        enum FadeCmd {
            Show,
            Hide,
        }
        impl<T: TextEngine> OverlayModel<T> for StaticFadeModel {
            type Command = FadeCmd;
            type Action = usize;
            type Pointer = TestPointer;
            fn apply(&mut self, cmd: FadeCmd, _: &Cx<'_, T>) -> Ops<usize> {
                match cmd {
                    FadeCmd::Show => {
                        self.visible = true;
                        self.alpha = 0.2;
                        vec![WindowOp::Redraw]
                    }
                    FadeCmd::Hide => {
                        self.visible = false;
                        vec![WindowOp::Hide]
                    }
                }
            }
            fn input(&mut self, _: PointerEvent, _: &Cx<'_, T>) -> Ops<usize> {
                Vec::new()
            }
            fn window_event(&mut self, _: WindowEvent, _: &Cx<'_, T>) -> Ops<usize> {
                Vec::new()
            }
            fn set_look(&mut self, _: &Look) -> Ops<usize> {
                Vec::new()
            }
            fn on_frame(&mut self, _: f32, _: &Cx<'_, T>) -> Ops<usize> {
                self.alpha = (self.alpha + 0.2).min(1.0);
                vec![WindowOp::Redraw]
            }
            fn wants_frames(&self, _: Instant) -> bool {
                self.visible && self.alpha < 1.0
            }
            fn is_static_transition(&self) -> bool {
                self.visible
            }
            fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
                self.visible.then_some(FrameSpec {
                    bounds: PxRect::new(10, 20, 64, 64),
                    dpi: cx.dpi,
                    alpha: self.alpha,
                })
            }
            fn draw<C: Canvas<Text = T>>(&self, _: &mut C, _: Instant) {
                self.draws.set(self.draws.get() + 1);
            }
            fn hit(&self) -> u32 {
                0
            }
        }
        struct StaticFadeWindow;
        impl OverlaySpec for StaticFadeWindow {
            const NAME: &'static str = "SayItOverlayStaticFadeRegression";
            const TITLE: &'static str = "";
            const PLACEMENT: Placement = Placement::Free;
            const CLICK_THROUGH: bool = true;
            type Command = FadeCmd;
            type Action = usize;
            type Model<T: TextEngine + 'static> = StaticFadeModel;
            fn model<T: TextEngine + 'static>(_: u32, _: &Look) -> StaticFadeModel {
                StaticFadeModel::default()
            }
            fn dispatch(_: usize) {}
        }

        let _seams = super::super::test_seams::OffscreenGuard::new(96);
        let window = TestWindowGuard(create_window::<StaticFadeWindow>().unwrap());
        apply::<StaticFadeWindow>(window.0, FadeCmd::Show);
        assert_eq!(
            with_state::<StaticFadeWindow, _>(window.0, |s| s.model.draws.get()),
            Some(1)
        );
        // 后续静态过渡帧经由 WM_FRAME_TICK 推进透明度，但不得触发完整 D2D 重绘。
        for _ in 0..3 {
            unsafe {
                SendMessageW(window.0, WM_FRAME_TICK, WPARAM(0), LPARAM(0));
            }
        }
        assert_eq!(
            with_state::<StaticFadeWindow, _>(window.0, |s| s.model.draws.get()),
            Some(1),
            "静态过渡期间应复用已有 DIB 零重绘上屏"
        );
        let cap = capture::<StaticFadeWindow>(window.0).expect("visible capture");
        assert!(cap.presented.alpha > 150);
        // 隐藏后立刻释放 DIB 与上屏快照。
        apply::<StaticFadeWindow>(window.0, FadeCmd::Hide);
        assert!(capture::<StaticFadeWindow>(window.0).is_none());
    }

    #[test]
    fn native_host_high_res_pacer_period_and_timer_stay_within_60fps_floor() {
        let period = display_frame_period();
        assert!(
            period >= MIN_FRAME_PERIOD && period <= MAX_FRAME_PERIOD,
            "unexpected frame period: {period:?}"
        );
        let timer = HighResTimer::create().expect("high-resolution waitable timer");
        let start = Instant::now();
        let mut target = start;
        for _ in 0..4 {
            target += Duration::from_millis(16);
            timer.wait_until(target);
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(55) && elapsed < Duration::from_millis(200),
            "4x16ms high-res timer elapsed unexpectedly: {elapsed:?}"
        );
    }
}
