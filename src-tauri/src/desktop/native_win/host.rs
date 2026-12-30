//! Win32 消息先生成有序副作用，再释放状态借用执行；系统拖拽可进入嵌套消息循环。
//! 全部生产原生悬浮窗共享唯一一条高优先级 UI 线程（`sayit-native-overlay`）、一套 D2D/DWrite
//! 资源与一份按需裁剪的软件渲染目标；闲置后自动释放 WARP 渲染目标、本地 DIB 与隐藏的 GPU 设备。
use super::d2d::{D2dCanvas, DWriteText, SharedGraphics};
use super::gpu::GpuSurface;
use super::{
    overlay_now, system_dpi, window_dpi, OverlaySurface, WM_COMMAND_QUEUED, WM_FRAME_TICK,
    WM_IDLE_TRIM,
};
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::Look;
use sayit_overlay_core::spec::{OverlaySpec, Placement};
use sayit_overlay_core::window::*;
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_CLASS_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, ScreenToClient,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    TIMER_ALL_ACCESS,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateWaitableTimerExW(
        timer_attributes: *const std::ffi::c_void,
        timer_name: PCWSTR,
        flags: u32,
        desired_access: u32,
    ) -> HANDLE;
}
use windows::Win32::UI::Input::Ime::{
    ImmAssociateContext, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT,
    COMPOSITIONFORM, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IME_COMPOSITION_STRING,
    ISC_SHOWUICOMPOSITIONWINDOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, KillTimer, PostMessageW, RegisterClassW,
    SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, SystemParametersInfoW, TranslateMessage, WindowFromPoint, GWLP_USERDATA,
    GWL_EXSTYLE, HTCAPTION, HTCLIENT, HWND_MESSAGE, HWND_TOPMOST, MA_NOACTIVATE, MSG,
    SPI_GETWHEELSCROLLLINES, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WHEEL_DELTA, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_MOVE, WM_NCLBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub(crate) const FRAME_TIMER: usize = 1;
const IDLE_TRIM_TIMER: usize = 2;
const WAKEUP_TIMER: usize = 3;
const CURSOR_POLL_TIMER: usize = 4;
const IDLE_TRIM_MS: u32 = 5_000;
const CURSOR_POLL_MS: u32 = CURSOR_POLL_INTERVAL.as_millis() as u32;
/// 高精度节拍周期上下限：60Hz 保底（16.67ms），高刷屏上限 120Hz（8.33ms），兼顾顺滑度与低 CPU 占用。
const MAX_FRAME_PERIOD: Duration = Duration::from_nanos(16_666_667);
const MIN_FRAME_PERIOD: Duration = Duration::from_nanos(8_333_333);
// windows crate 将此常量放在未启用的 UI_Controls 特性中，值来自 winuser.h。
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

type Model<W> = <W as OverlaySpec>::Model<DWriteText>;
type Command<W> = <W as OverlaySpec>::Command;
type Action<W> = <W as OverlaySpec>::Action;
type Pointer<W> = <Model<W> as OverlayModel<DWriteText>>::Pointer;
type Hit<W> = <Pointer<W> as PointerModel>::Hit;

struct Host<W: OverlaySpec> {
    model: Model<W>,
    /// WM_CHAR 逐个送来 UTF-16 码元；高代理项先存着，等低代理项到了再拼成一个字。
    high_surrogate: Option<u16>,
    pointer: Pointer<W>,
    graphics: Rc<SharedGraphics>,
    surface: OverlaySurface,
    /// 自上次完整重绘以来是否发生过非帧时钟状态变化；为 false 且模型处于静态过渡时直接零重绘上屏。
    surface_dirty: bool,
    /// 最近一次模型对应的命中表缓存；任何模型变更后失效，避免鼠标移动与 WM_SETCURSOR 反复重建。
    cached_hit: Option<Hit<W>>,
    cached_dpi: u32,
    cached_area: Option<PxRect>,
    /// 最近一帧光栅化与上屏耗时（微秒），仅在触发 frameStall 诊断事件时上报，用于定位卡顿阶段。
    last_draw_us: u64,
    last_present_us: u64,
    clock: FrameClock,
    pacer: Option<PacerHandle>,
    cursor_polling: bool,
    /// 系统拖拽（`WM_NCLBUTTONDOWN(HTCAPTION)` 嵌套消息循环）进行中。
    /// 期间位置由操作系统实时掌控，普通动画重绘或 `SetBounds`/`MoveTo` 不得把窗口拉回拖前旧坐标。
    dragging: bool,
    /// 处理 `WM_DPICHANGED` 期间临时放行 `SetBounds` 移动，确保混屏 DPI 拖拽时能应用系统建议矩形。
    allow_drag_reposition: bool,
}

/// `Placement::FollowFocus` 在批处理前的屏幕工作区与 DPI 决策（无显式锚点）：
/// - 隐藏态：按当前焦点屏（前台外部窗口优先，退回鼠标与主屏）刷新工作区与对应缩放，保证每次唤起都落在目标屏且首帧尺寸不跳动；
/// - 可见态且已有锁定屏：保持当前屏幕不随听写中途移鼠标跳屏，仅在需要时同步 DPI；
/// - 可见态但缓存被显示变更清空：按窗口当前所在屏刷新，不跳去其他屏。
fn resolve_follow_focus_layout(
    visible: bool,
    cached_area: Option<PxRect>,
    cached_dpi: u32,
    fallback_dpi: u32,
    focus_monitor: impl FnOnce() -> (PxRect, Option<u32>),
    window_monitor: impl FnOnce() -> (PxRect, Option<u32>),
) -> (PxRect, u32) {
    if !visible || cached_area.is_none() {
        let (area, monitor_dpi) = if visible {
            window_monitor()
        } else {
            focus_monitor()
        };
        let next_dpi = monitor_dpi.unwrap_or(fallback_dpi);
        let dpi = if next_dpi != 0 { next_dpi } else { cached_dpi };
        (area, dpi)
    } else {
        let dpi = if fallback_dpi != 0 {
            fallback_dpi
        } else {
            cached_dpi
        };
        (cached_area.unwrap_or_default(), dpi)
    }
}

/// 显式锚点状态变化时传给 `resolve_follow_focus_layout_with_anchor` 的可见态：
/// 从显式锚点切回无锚点（如鼠标跟随切回屏幕底部）时按非锁屏语义重算焦点屏，避免残留旧锚点屏工作区与 DPI。
fn follow_focus_sync_visible_on_anchor_change(
    visible: bool,
    next_anchor: Option<PlacementAnchor>,
) -> bool {
    next_anchor.is_some() && visible
}

/// 携带显式 `placement_anchor`（如鼠标跟随 `SetCursorAnchor`）时的屏幕与 DPI 决策：
/// 只要存在显式锚点，即使旧窗口仍在另一块不同 DPI 屏上淡出，也按锚点所在显示器刷新工作区与 DPI，
/// 防止双屏混 DPI 切屏时胶囊被旧工作区钳死在旧屏边缘。
fn resolve_follow_focus_layout_with_anchor(
    visible: bool,
    cached_area: Option<PxRect>,
    cached_dpi: u32,
    fallback_dpi: u32,
    anchor: Option<PlacementAnchor>,
    anchor_monitor: impl FnOnce(PlacementAnchor) -> (PxRect, Option<u32>),
    focus_monitor: impl FnOnce() -> (PxRect, Option<u32>),
    window_monitor: impl FnOnce() -> (PxRect, Option<u32>),
) -> (PxRect, u32) {
    if let Some(anchor) = anchor {
        let (area, monitor_dpi) = anchor_monitor(anchor);
        let next_dpi = monitor_dpi.unwrap_or(fallback_dpi);
        let dpi = if next_dpi != 0 { next_dpi } else { cached_dpi };
        return (area, dpi);
    }
    resolve_follow_focus_layout(
        visible,
        cached_area,
        cached_dpi,
        fallback_dpi,
        focus_monitor,
        window_monitor,
    )
}

impl<W: OverlaySpec> Host<W> {
    fn layout_context(&mut self, hwnd: HWND, refresh_area: bool) -> (u32, PxRect) {
        #[cfg(test)]
        let dpi = super::test_seams::dpi().unwrap_or(self.cached_dpi);
        #[cfg(not(test))]
        let dpi = self.cached_dpi;
        let area = if refresh_area || self.cached_area.is_none() {
            let next = if W::PLACEMENT == Placement::FollowFocus {
                if let Some(anchor) = self.model.placement_anchor() {
                    anchor_monitor_area_and_dpi(anchor).0
                } else {
                    placement_area(W::PLACEMENT, hwnd)
                }
            } else {
                placement_area(W::PLACEMENT, hwnd)
            };
            self.cached_area = Some(next);
            next
        } else {
            self.cached_area.unwrap_or_default()
        };
        (dpi, area)
    }

    fn sync_follow_focus_monitor(
        &mut self,
        hwnd: HWND,
        visible: bool,
        fallback_dpi: u32,
        anchor: Option<PlacementAnchor>,
    ) {
        let (area, next_dpi) = resolve_follow_focus_layout_with_anchor(
            visible,
            self.cached_area,
            self.cached_dpi,
            fallback_dpi,
            anchor,
            anchor_monitor_area_and_dpi,
            focus_monitor_area_and_dpi,
            || window_monitor_area_and_dpi(hwnd, true),
        );
        self.cached_area = Some(area);
        if next_dpi != 0 && next_dpi != self.cached_dpi {
            self.cached_dpi = next_dpi;
            self.surface.discard_dib();
        }
    }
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
                    let mut targets: Vec<Arc<PacerSlot>> = Vec::new();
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
                        targets.clear();
                        {
                            let guard = worker_slots.lock().unwrap_or_else(|e| e.into_inner());
                            for slot in guard.iter() {
                                if slot.active.load(Ordering::Acquire) {
                                    targets.push(slot.clone());
                                }
                            }
                        }
                        for slot in targets.drain(..) {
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

trait WindowSlot: Any + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn enqueue_look(&self, look: Look) -> bool;
    /// 仅在共享 UI 线程上调用：按批消费命令并按需创建窗口。
    fn drain_and_dispatch(&self);
    /// 仅在共享 UI 线程上调用：检查该窗口当前是否有活跃动画。
    fn is_animating(&self) -> bool;
    /// 仅在共享 UI 线程上调用：闲置裁剪表面资源与命中表缓存。
    fn trim_idle(&self) -> bool;
}

struct TypedSlot<W: OverlaySpec> {
    queue: Mutex<VecDeque<HostMessage<Command<W>>>>,
    scheduled: AtomicBool,
    /// 0 = 尚未创建；-1 = 创建失败；其它为共享 UI 线程上的窗口句柄。
    hwnd: AtomicIsize,
}

impl<W: OverlaySpec> TypedSlot<W> {
    fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            scheduled: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
        }
    }

    fn enqueue(&self, message: HostMessage<Command<W>>) -> bool {
        let Ok(mut queue) = self.queue.lock() else {
            return false;
        };
        queue.push_back(message);
        drop(queue);
        !self.scheduled.swap(true, Ordering::AcqRel)
    }
}

impl<W: OverlaySpec> WindowSlot for TypedSlot<W> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn enqueue_look(&self, look: Look) -> bool {
        self.enqueue(HostMessage::SetLook(look))
    }

    fn drain_and_dispatch(&self) {
        loop {
            let batch: Vec<HostMessage<Command<W>>> = self
                .queue
                .lock()
                .ok()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default();
            if batch.is_empty() {
                self.scheduled.store(false, Ordering::Release);
                let has_more = self
                    .queue
                    .lock()
                    .ok()
                    .is_some_and(|queue| !queue.is_empty());
                if has_more && !self.scheduled.swap(true, Ordering::AcqRel) {
                    continue;
                }
                break;
            }
            let mut raw = self.hwnd.load(Ordering::Acquire);
            if raw == 0 {
                raw = match create_window::<W>() {
                    Some(hwnd) => hwnd.0 as isize,
                    None => -1,
                };
                self.hwnd.store(raw, Ordering::Release);
            }
            if raw > 0 {
                dispatch_batch::<W>(HWND(raw as *mut _), batch);
            }
        }
    }

    fn is_animating(&self) -> bool {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw <= 0 {
            return false;
        }
        with_state::<W, _>(HWND(raw as *mut _), |state| state.clock.is_active()).unwrap_or(false)
    }

    fn trim_idle(&self) -> bool {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw <= 0 {
            return false;
        }
        with_state::<W, _>(HWND(raw as *mut _), |state| {
            state.cached_hit = None;
            state.surface.trim_idle()
        })
        .unwrap_or(false)
    }
}

struct OverlayHub {
    hwnd: isize,
    slots: Mutex<HashMap<TypeId, Arc<dyn WindowSlot>>>,
    ready: Mutex<VecDeque<Arc<dyn WindowSlot>>>,
}

thread_local! {
    static HUB_HWND: Cell<isize> = const { Cell::new(0) };
    static IDLE_TRIM_ARMED: Cell<bool> = const { Cell::new(false) };
}

static HUB: OnceLock<Option<OverlayHub>> = OnceLock::new();

fn hub() -> Option<&'static OverlayHub> {
    HUB.get_or_init(|| match start_overlay_hub() {
        Ok(hub) => Some(hub),
        Err(error) => {
            eprintln!("[native-overlay] {error}");
            None
        }
    })
    .as_ref()
}

fn start_overlay_hub() -> Result<OverlayHub, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<isize, String>>(1);
    std::thread::Builder::new()
        .name("sayit-native-overlay".to_string())
        .spawn(move || {
            super::raise_overlay_thread_priority();
            let hwnd = match create_hub_window() {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            };
            HUB_HWND.with(|cell| cell.set(hwnd.0 as isize));
            let _ = ready_tx.send(Ok(hwnd.0 as isize));
            let mut message = MSG::default();
            unsafe {
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                let _ = DestroyWindow(hwnd);
            }
            HUB_HWND.with(|cell| cell.set(0));
            IDLE_TRIM_ARMED.with(|cell| cell.set(false));
        })
        .map_err(|error| format!("创建原生窗口共享线程失败：{error}"))?;
    let hwnd = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "启动原生窗口共享线程超时".to_string())??;
    Ok(OverlayHub {
        hwnd,
        slots: Mutex::new(HashMap::new()),
        ready: Mutex::new(VecDeque::new()),
    })
}

fn create_hub_window() -> Result<HWND, String> {
    let class_name = HSTRING::from("SayItNativeOverlayHub");
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(hub_window_proc),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("注册消息中枢窗口类失败：{:?}", GetLastError()));
        }
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class_name,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            instance,
            None,
        )
        .map_err(|error| format!("创建消息中枢窗口失败：{error}"))
    }
}

unsafe extern "system" fn hub_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COMMAND_QUEUED => {
            if let Some(hub) = HUB.get().and_then(Option::as_ref) {
                loop {
                    let next = hub.ready.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(slot) = next else {
                        break;
                    };
                    slot.drain_and_dispatch();
                }
            }
            schedule_idle_trim_if_quiet();
            LRESULT(0)
        }
        WM_IDLE_TRIM => {
            disarm_idle_trim();
            perform_idle_trim();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == IDLE_TRIM_TIMER => {
            disarm_idle_trim();
            perform_idle_trim();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn any_window_animating() -> bool {
    let Some(hub) = HUB.get().and_then(Option::as_ref) else {
        return false;
    };
    let slots: Vec<Arc<dyn WindowSlot>> = hub
        .slots
        .lock()
        .map(|map| map.values().cloned().collect())
        .unwrap_or_default();
    slots.iter().any(|slot| slot.is_animating())
}

fn disarm_idle_trim() {
    let raw = HUB_HWND.with(Cell::get);
    if raw != 0 && IDLE_TRIM_ARMED.with(|cell| cell.replace(false)) {
        unsafe {
            let _ = KillTimer(HWND(raw as *mut _), IDLE_TRIM_TIMER);
        }
    }
}

fn schedule_idle_trim_if_quiet() {
    let raw = HUB_HWND.with(Cell::get);
    if raw == 0 || IDLE_TRIM_ARMED.with(Cell::get) {
        return;
    }
    if any_window_animating() {
        return;
    }
    unsafe {
        if SetTimer(HWND(raw as *mut _), IDLE_TRIM_TIMER, IDLE_TRIM_MS, None) != 0 {
            IDLE_TRIM_ARMED.with(|cell| cell.set(true));
        }
    }
}

fn perform_idle_trim() {
    if any_window_animating() {
        return;
    }
    if let Some(hub) = HUB.get().and_then(Option::as_ref) {
        let slots: Vec<Arc<dyn WindowSlot>> = hub
            .slots
            .lock()
            .map(|map| map.values().cloned().collect())
            .unwrap_or_default();
        for slot in slots {
            slot.trim_idle();
        }
    }
    SharedGraphics::trim_idle_current_thread();
}

/// 通知共享 UI 线程立刻回收空闲的软件渲染目标、已上传 DIB 与隐藏窗口的 GPU 设备。
pub(crate) fn trim_idle() {
    let Some(hub) = HUB.get().and_then(Option::as_ref) else {
        return;
    };
    unsafe {
        let _ = PostMessageW(
            HWND(hub.hwnd as *mut _),
            WM_IDLE_TRIM,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn wake_hub(hub: &OverlayHub, slot: Arc<dyn WindowSlot>) {
    if let Ok(mut ready) = hub.ready.lock() {
        ready.push_back(slot);
    }
    unsafe {
        let _ = PostMessageW(
            HWND(hub.hwnd as *mut _),
            WM_COMMAND_QUEUED,
            WPARAM(0),
            LPARAM(0),
        );
    }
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
    let Some(hub) = HUB.get().and_then(Option::as_ref) else {
        return;
    };
    let slots: Vec<Arc<dyn WindowSlot>> = hub
        .slots
        .lock()
        .expect("overlay slot registry poisoned")
        .values()
        .cloned()
        .collect();
    for slot in slots {
        if slot.enqueue_look(look) {
            wake_hub(hub, slot);
        }
    }
}

fn enqueue_command<W: OverlaySpec>(hub: &OverlayHub, slot: Arc<dyn WindowSlot>, command: Command<W>) {
    if let Some(typed) = slot.as_any().downcast_ref::<TypedSlot<W>>() {
        if typed.enqueue(HostMessage::Command(command)) {
            wake_hub(hub, slot);
        }
    }
}

/// 第一条命令按需注册窗口槽并唤醒共享 UI 线程创建窗口。
pub(crate) fn post<W: OverlaySpec>(command: Command<W>) {
    let Some(hub) = hub() else {
        return;
    };
    let slot = {
        let mut slots = hub.slots.lock().expect("overlay slot registry poisoned");
        slots
            .entry(TypeId::of::<W>())
            .or_insert_with(|| Arc::new(TypedSlot::<W>::new()))
            .clone()
    };
    enqueue_command::<W>(hub, slot, command);
}

/// 只在窗口槽已经注册时投递。
pub(crate) fn post_if_started<W: OverlaySpec>(command: Command<W>) {
    let Some(hub) = HUB.get().and_then(Option::as_ref) else {
        return;
    };
    let slot = {
        let slots = hub.slots.lock().expect("overlay slot registry poisoned");
        slots.get(&TypeId::of::<W>()).cloned()
    };
    if let Some(slot) = slot {
        enqueue_command::<W>(hub, slot, command);
    }
}

pub(crate) fn started<W: OverlaySpec>() -> bool {
    let Some(hub) = HUB.get().and_then(Option::as_ref) else {
        return false;
    };
    hub.slots
        .lock()
        .expect("overlay slot registry poisoned")
        .contains_key(&TypeId::of::<W>())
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
    let actual_dpi = window_dpi(hwnd);
    let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
    let result = with_state::<W, _>(hwnd, |state| {
        let prev_anchor = if W::PLACEMENT == Placement::FollowFocus {
            let anchor = state.model.placement_anchor();
            state.sync_follow_focus_monitor(hwnd, visible, actual_dpi, anchor);
            anchor
        } else {
            if actual_dpi != 0 && actual_dpi != state.cached_dpi {
                state.cached_dpi = actual_dpi;
                state.surface.discard_dib();
            }
            None
        };
        let refresh_area = W::PLACEMENT != Placement::FollowFocus;
        let (mut dpi, mut area) = state.layout_context(hwnd, refresh_area);
        state.surface_dirty = true;
        state.cached_hit = None;
        let mut combined = Vec::new();
        let mut cur_anchor = prev_anchor;
        for message in messages {
            let cx = Cx {
                now,
                dpi,
                area,
                text: &state.graphics.text,
            };
            let step = match message {
                HostMessage::Command(command) => state.model.apply(command, &cx),
                HostMessage::SetLook(look) => state.model.set_look(&look),
            };
            combined.extend(step);
            if W::PLACEMENT == Placement::FollowFocus {
                let next_anchor = state.model.placement_anchor();
                if next_anchor != cur_anchor {
                    cur_anchor = next_anchor;
                    let sync_visible =
                        follow_focus_sync_visible_on_anchor_change(visible, next_anchor);
                    state.sync_follow_focus_monitor(hwnd, sync_visible, actual_dpi, next_anchor);
                    let next_layout = state.layout_context(hwnd, false);
                    dpi = next_layout.0;
                    area = next_layout.1;
                }
            }
        }
        (coalesce_redraws(combined), dpi, area)
    });
    if let Some((ops, dpi, area)) = result {
        execute::<W>(hwnd, ops, now, Some((dpi, area)));
        finish::<W>(hwnd, now);
        sync_cursor_if_hovered::<W>(hwnd);
    }
}

fn update_inner<W: OverlaySpec>(
    hwnd: HWND,
    now: Instant,
    mark_dirty: bool,
    refresh_area: bool,
    f: impl FnOnce(&mut Model<W>, &Cx<'_, DWriteText>) -> Ops<Action<W>>,
) {
    let result = with_state::<W, _>(hwnd, |state| {
        let (dpi, area) = state.layout_context(hwnd, refresh_area);
        if mark_dirty {
            state.surface_dirty = true;
        }
        state.cached_hit = None;
        let ops = f(
            &mut state.model,
            &Cx {
                now,
                dpi,
                area,
                text: &state.graphics.text,
            },
        );
        (ops, dpi, area)
    });
    if let Some((ops, dpi, area)) = result {
        execute::<W>(hwnd, ops, now, Some((dpi, area)));
        finish::<W>(hwnd, now);
        if mark_dirty {
            sync_cursor_if_hovered::<W>(hwnd);
        }
    }
}
fn update<W: OverlaySpec>(
    hwnd: HWND,
    now: Instant,
    f: impl FnOnce(&mut Model<W>, &Cx<'_, DWriteText>) -> Ops<Action<W>>,
) {
    update_inner::<W>(hwnd, now, true, false, f);
}
#[cfg(test)]
pub(crate) fn apply<W: OverlaySpec>(hwnd: HWND, command: Command<W>) {
    update_inner::<W>(hwnd, overlay_now(), true, true, |model, cx| {
        model.apply(command, cx)
    });
}
#[cfg(test)]
pub(crate) fn set_window_look<W: OverlaySpec>(hwnd: HWND, look: Look) {
    update_inner::<W>(hwnd, overlay_now(), true, false, |model, _| {
        model.set_look(&look)
    });
}
fn window_event<W: OverlaySpec>(hwnd: HWND, event: WindowEvent, now: Instant) {
    update::<W>(hwnd, now, |model, cx| model.window_event(event, cx));
}
fn window_event_with_area<W: OverlaySpec>(
    hwnd: HWND,
    event: WindowEvent,
    now: Instant,
    area_override: PxRect,
) {
    let actual_dpi = window_dpi(hwnd);
    let result = with_state::<W, _>(hwnd, |state| {
        if actual_dpi != 0 && actual_dpi != state.cached_dpi {
            state.cached_dpi = actual_dpi;
            state.surface.discard_dib();
        }
        let (dpi, fallback_area) = state.layout_context(hwnd, false);
        let area = if area_override.width > 0 && area_override.height > 0 {
            area_override
        } else {
            fallback_area
        };
        state.surface_dirty = true;
        state.cached_hit = None;
        let ops = state.model.window_event(
            event,
            &Cx {
                now,
                dpi,
                area,
                text: &state.graphics.text,
            },
        );
        (ops, dpi, area)
    });
    if let Some((ops, dpi, area)) = result {
        execute::<W>(hwnd, ops, now, Some((dpi, area)));
        finish::<W>(hwnd, now);
        sync_cursor_if_hovered::<W>(hwnd);
    }
}
fn monitor_work_area_for_rect(rect: RECT) -> PxRect {
    let mut area = RECT::default();
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            area = info.rcWork;
        }
    }
    px_rect(area)
}
fn sync_timer<W: OverlaySpec>(hwnd: HWND, now: Instant) {
    let (transition, wakeup_change, cursor_poll_change) = with_state::<W, _>(hwnd, |state| {
        let want_frames = state.model.wants_frames(now);
        let transition = state.clock.sync(want_frames);
        if let Some(active) = transition {
            if active && state.pacer.is_none() {
                state.pacer = PacerHandle::register(hwnd);
            }
            if let Some(pacer) = &state.pacer {
                pacer.set_active(active);
            }
        }
        let wakeup = (!want_frames)
            .then(|| state.model.next_wakeup(now))
            .flatten();
        let wakeup_change = state.clock.sync_wakeup(wakeup);
        let want_cursor_poll = state.model.wants_cursor_poll();
        let cursor_poll_change = (want_cursor_poll != state.cursor_polling).then(|| {
            state.cursor_polling = want_cursor_poll;
            want_cursor_poll
        });
        (transition, wakeup_change, cursor_poll_change)
    })
    .unwrap_or((None, None, None));
    #[cfg(test)]
    let offscreen = super::test_seams::offscreen();
    #[cfg(not(test))]
    let offscreen = false;
    if let Some(next_wakeup) = wakeup_change {
        if !offscreen {
            unsafe {
                match next_wakeup {
                    Some(deadline) => {
                        let delay_ms = deadline
                            .saturating_duration_since(now)
                            .as_millis()
                            .clamp(1, u32::MAX as u128) as u32;
                        let _ = SetTimer(hwnd, WAKEUP_TIMER, delay_ms, None);
                    }
                    None => {
                        let _ = KillTimer(hwnd, WAKEUP_TIMER);
                    }
                }
            }
        }
    }
    if let Some(enable) = cursor_poll_change {
        if !offscreen {
            unsafe {
                if enable {
                    let _ = SetTimer(hwnd, CURSOR_POLL_TIMER, CURSOR_POLL_MS, None);
                } else {
                    let _ = KillTimer(hwnd, CURSOR_POLL_TIMER);
                }
            }
        }
    }
    match transition {
        Some(true) => disarm_idle_trim(),
        Some(false) => schedule_idle_trim_if_quiet(),
        None => {}
    }
}
fn finish<W: OverlaySpec>(hwnd: HWND, now: Instant) {
    sync_timer::<W>(hwnd, now);
}
fn redraw<W: OverlaySpec>(hwnd: HWND, now: Instant, cached_layout: Option<(u32, PxRect)>) {
    let draw_started = Instant::now();
    let presentation = with_state::<W, _>(hwnd, |state| {
        let (dpi, area) = cached_layout.unwrap_or_else(|| state.layout_context(hwnd, false));
        let cx = Cx {
            now,
            dpi,
            area,
            text: &state.graphics.text,
        };
        state.cached_hit = None;
        let frame = state.model.prepare_frame(&cx)?;
        let (draw_x, draw_y) = if state.dragging && !state.allow_drag_reposition {
            let mut live = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut live) }.is_ok() {
                (live.left, live.top)
            } else {
                (frame.bounds.x, frame.bounds.y)
            }
        } else {
            (frame.bounds.x, frame.bounds.y)
        };
        let alpha = (frame.alpha * 255.0).round() as u8;
        if !state.surface_dirty && state.model.is_static_transition() {
            if let Some(cached) = state.surface.present_cached(
                draw_x,
                draw_y,
                frame.bounds.width,
                frame.bounds.height,
                alpha,
            ) {
                state.last_draw_us = 0;
                return cached;
            }
        }
        let dirty = state.model.dirty_bounds();
        let mut resources = state.graphics.resources.borrow_mut();
        let mut software = state.graphics.software.borrow_mut();
        let presented = state.surface.draw_frame(
            &state.graphics.d2d,
            &mut software,
            frame.dpi,
            draw_x,
            draw_y,
            frame.bounds.width,
            frame.bounds.height,
            alpha,
            dirty,
            W::NAME,
            |target, brush, tint_brushes, blur_scratch| {
                let mut canvas = D2dCanvas::new(
                    target,
                    brush,
                    tint_brushes,
                    &state.graphics.text,
                    &state.graphics.d2d,
                    &mut resources,
                    frame.dpi,
                )
                .with_blur_scratch(blur_scratch);
                state.model.draw(&mut canvas, now);
            },
        );
        drop(software);
        drop(resources);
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
        schedule_idle_trim_if_quiet();
    }
}
fn execute<W: OverlaySpec>(
    hwnd: HWND,
    ops: Ops<Action<W>>,
    now: Instant,
    mut cached_layout: Option<(u32, PxRect)>,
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
                    state.cached_hit = None;
                });
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                schedule_idle_trim_if_quiet();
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
                let lock_drag_pos = with_state::<W, _>(hwnd, |state| {
                    state.surface.invalidate_bounds();
                    state.dragging && !state.allow_drag_reposition
                })
                .unwrap_or(false);
                // GPU 合成窗口随后紧跟 Redraw 时，由 GpuPresentation::present 在新帧提交后
                // 原子执行 SetWindowPos + dcomp.Commit，避免旧交换链提前挪位导致 1 帧闪烁。
                let defer_to_gpu_present =
                    W::GPU_COMPOSITION && last_redraw.is_some_and(|r| r > idx);
                if !defer_to_gpu_present {
                    unsafe {
                        let flags = if lock_drag_pos {
                            SWP_NOMOVE | SWP_NOACTIVATE
                        } else {
                            SWP_NOACTIVATE
                        };
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            bounds.x,
                            bounds.y,
                            bounds.width,
                            bounds.height,
                            flags,
                        );
                    }
                    // 隐藏窗口首次跨不同 DPI 屏移动后系统可能未发 WM_DPICHANGED，仅同步缓存 DPI 供后续重绘读取，
                    // 不伪造 suggested=0 的 DpiChanged 以免影响窗口定位。
                    if !lock_drag_pos {
                        let actual_dpi = window_dpi(hwnd);
                        let dpi_changed = with_state::<W, _>(hwnd, |state| {
                            if actual_dpi != 0 && actual_dpi != state.cached_dpi {
                                state.cached_dpi = actual_dpi;
                                state.cached_area = None;
                                state.cached_hit = None;
                                state.surface.discard_dib();
                                state.surface_dirty = true;
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                        if dpi_changed {
                            cached_layout = None;
                        }
                    }
                }
            }
            WindowOp::MoveTo { x, y } => {
                let lock_drag_pos = with_state::<W, _>(hwnd, |state| {
                    state.surface.invalidate_bounds();
                    state.dragging && !state.allow_drag_reposition
                })
                .unwrap_or(false);
                if !lock_drag_pos {
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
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
                struct DragGuard<W: OverlaySpec>(HWND, std::marker::PhantomData<W>);
                impl<W: OverlaySpec> Drop for DragGuard<W> {
                    fn drop(&mut self) {
                        with_state::<W, _>(self.0, |state| state.dragging = false);
                    }
                }
                with_state::<W, _>(hwnd, |state| state.dragging = true);
                let drag_guard = DragGuard::<W>(hwnd, std::marker::PhantomData);
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                }
                drop(drag_guard);
                unsafe {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        let work = monitor_work_area_for_rect(rect);
                        window_event_with_area::<W>(
                            hwnd,
                            WindowEvent::SystemDragEnded {
                                bounds: px_rect(rect),
                            },
                            overlay_now(),
                            work,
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
    with_state::<W, _>(hwnd, |state| {
        let hit = state.cached_hit.get_or_insert_with(|| state.model.hit());
        state.pointer.ime_rect(hit)
    })
    .flatten()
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
    let steps = with_state::<W, _>(hwnd, |state| {
        let hit = state.cached_hit.get_or_insert_with(|| state.model.hit());
        state.pointer.event(event, hit)
    })
    .unwrap_or_default();
    if matches!(event, PointerEvent::LeftDown { .. }) {
        unsafe {
            SetCapture(hwnd);
        }
    }
    for step in steps {
        match step {
            PointerStep::Op(op) => execute::<W>(hwnd, vec![op], now, None),
            PointerStep::Model(input) => update::<W>(hwnd, now, |model, cx| model.input(input, cx)),
        }
    }
    // 等点击引发的模型状态切换完成后再释放捕获，避免 ReleaseCapture 提前触发 WM_SETCURSOR 闪烁旧光标。
    if matches!(event, PointerEvent::LeftUp { .. }) {
        unsafe {
            let _ = ReleaseCapture();
        }
    }
    finish::<W>(hwnd, now);
    sync_cursor_if_hovered::<W>(hwnd);
}
/// 状态或点击改变命中区后，若指针正落在本窗口上，立刻同步光标形状，不必等下一次 WM_MOUSEMOVE。
fn sync_cursor_if_hovered<W: OverlaySpec>(hwnd: HWND) {
    #[cfg(test)]
    if super::test_seams::offscreen() {
        return;
    }
    let mut point = POINT::default();
    unsafe {
        if GetCursorPos(&mut point).is_err() || WindowFromPoint(point) != hwnd {
            return;
        }
    }
    let cursor = with_state::<W, _>(hwnd, |state| {
        let hit = state.cached_hit.get_or_insert_with(|| state.model.hit());
        let shape = state.pointer.cursor(hit);
        state.graphics.cursor(shape)
    })
    .flatten();
    if let Some(cursor) = cursor {
        unsafe {
            SetCursor(cursor);
        }
    }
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
fn placement_area(placement: Placement, hwnd: HWND) -> PxRect {
    match placement {
        Placement::FollowFocus => {
            if !hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                window_monitor_area_and_dpi(hwnd, true).0
            } else {
                focus_monitor_area_and_dpi().0
            }
        }
        Placement::Screen => primary_area(false),
        Placement::Free => PxRect::default(),
    }
}
fn monitor_area_and_dpi(monitor: HMONITOR, work: bool) -> (PxRect, Option<u32>) {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let mut dpi = None;
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            area = if work { info.rcWork } else { info.rcMonitor };
        }
        let mut dpi_x: u32 = 0;
        let mut dpi_y: u32 = 0;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x >= 96
        {
            dpi = Some(dpi_x);
        }
    }
    (px_rect(area), dpi)
}
fn anchor_monitor_area_and_dpi(anchor: PlacementAnchor) -> (PxRect, Option<u32>) {
    #[cfg(test)]
    if super::test_seams::offscreen() {
        return (primary_area(true), None);
    }
    unsafe {
        let monitor = MonitorFromPoint(
            POINT {
                x: anchor.px.0,
                y: anchor.px.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        monitor_area_and_dpi(monitor, true)
    }
}
fn external_foreground_window() -> Option<HWND> {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() || IsIconic(foreground).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        Some(foreground)
    }
}
/// 焦点屏工作区与有效 DPI（无显式锚点时的底部居中定位）：
/// 优先取前台外部窗口（非本进程且未最小化）所在显示器，取不到时退回当前鼠标所在屏，
/// 最后退回主屏（与 macOS `NSScreen::mainScreen` 语义对齐）。
/// 离屏快照测试固定用主屏，避免基准随测试机窗口/鼠标位置漂移。
fn focus_monitor_area_and_dpi() -> (PxRect, Option<u32>) {
    #[cfg(test)]
    if super::test_seams::offscreen() {
        return (primary_area(true), None);
    }
    unsafe {
        let monitor = if let Some(foreground) = external_foreground_window() {
            MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut point = POINT::default();
            if GetCursorPos(&mut point).is_ok() {
                MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        };
        monitor_area_and_dpi(monitor, true)
    }
}
fn window_monitor_area_and_dpi(hwnd: HWND, work: bool) -> (PxRect, Option<u32>) {
    #[cfg(test)]
    if super::test_seams::offscreen() {
        return (primary_area(work), None);
    }
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        monitor_area_and_dpi(monitor, work)
    }
}
fn primary_area(work: bool) -> PxRect {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        monitor_area_and_dpi(monitor, work).0
    }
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
                state.clock.clear_wakeup();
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
            update_inner::<W>(hwnd, now, false, false, |model, cx| model.on_frame(dt, cx));
        }
        WM_TIMER if wparam.0 == WAKEUP_TIMER => {
            let _ = unsafe { KillTimer(hwnd, WAKEUP_TIMER) };
            with_state::<W, _>(hwnd, |state| {
                state.clock.clear_wakeup();
            });
            update_inner::<W>(hwnd, now, false, false, |model, cx| {
                model.on_frame(FIRST_FRAME_DT, cx)
            });
        }
        WM_TIMER if wparam.0 == CURSOR_POLL_TIMER => {
            let cursor = cursor_position();
            let result = with_state::<W, _>(hwnd, |state| {
                let (dpi, area) = state.layout_context(hwnd, false);
                state.cached_hit = None;
                let ops = state.model.on_cursor_poll(
                    cursor,
                    &Cx {
                        now,
                        dpi,
                        area,
                        text: &state.graphics.text,
                    },
                );
                if ops.iter().any(|op| matches!(op, WindowOp::Redraw)) {
                    state.surface_dirty = true;
                }
                (ops, dpi, area)
            });
            if let Some((ops, dpi, area)) = result {
                execute::<W>(hwnd, ops, now, Some((dpi, area)));
                finish::<W>(hwnd, now);
            }
        }
        WM_MOUSEACTIVATE if !W::FOCUSABLE => return LRESULT(MA_NOACTIVATE as isize),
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
            let _ = unsafe { ScreenToClient(hwnd, &mut point) };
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
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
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
                None => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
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
                px_rect(unsafe { *(lparam.0 as *const RECT) })
            } else {
                PxRect::default()
            };
            struct DpiRepositionGuard<W: OverlaySpec>(HWND, std::marker::PhantomData<W>);
            impl<W: OverlaySpec> Drop for DpiRepositionGuard<W> {
                fn drop(&mut self) {
                    with_state::<W, _>(self.0, |state| state.allow_drag_reposition = false);
                }
            }
            with_state::<W, _>(hwnd, |state| {
                if dpi != 0 {
                    state.cached_dpi = dpi;
                }
                state.cached_area = None;
                state.cached_hit = None;
                state.surface.discard_dib();
                state.surface_dirty = true;
                state.allow_drag_reposition = true;
            });
            let _dpi_guard = DpiRepositionGuard::<W>(hwnd, std::marker::PhantomData);
            window_event::<W>(hwnd, WindowEvent::DpiChanged { dpi, suggested }, now);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            with_state::<W, _>(hwnd, |state| {
                state.cached_area = None;
            });
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_SETCURSOR if (lparam.0 & 0xffff) == HTCLIENT as isize => {
            let cursor = with_state::<W, _>(hwnd, |state| {
                let hit = state.cached_hit.get_or_insert_with(|| state.model.hit());
                let shape = state.pointer.cursor(hit);
                state.graphics.cursor(shape)
            })
            .flatten();
            if let Some(cursor) = cursor {
                unsafe { SetCursor(cursor) };
            }
            return LRESULT(1);
        }
        WM_DESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut RefCell<Host<W>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}
pub(crate) fn create_window<W: OverlaySpec>() -> Option<HWND> {
    let result = (|| -> Result<_, String> {
        let graphics = SharedGraphics::for_current_thread()?;
        let (area, initial_dpi) = match W::PLACEMENT {
            Placement::FollowFocus => focus_monitor_area_and_dpi(),
            Placement::Screen => (primary_area(false), None),
            Placement::Free => (PxRect::default(), None),
        };
        let dpi = initial_dpi.unwrap_or_else(system_dpi);
        let look = current_look();
        let mut model = W::model::<DWriteText>(dpi, &look);
        let bounds = model
            .prepare_frame(&Cx {
                now: overlay_now(),
                dpi,
                area,
                text: &graphics.text,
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
                    Ok(gpu_hwnd) => match GpuSurface::new(gpu_hwnd, &graphics.d2d) {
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
            if !W::FOCUSABLE {
                // 非聚焦悬浮窗不需要输入法上下文，解绑后避免系统为其分配 TSF/IMM 结构。
                let _ = ImmAssociateContext(hwnd, HIMC::default());
            }
            let actual_dpi = window_dpi(hwnd);
            let state = Box::new(RefCell::new(Host::<W> {
                model,
                high_surrogate: None,
                pointer: Default::default(),
                graphics,
                surface,
                surface_dirty: true,
                cached_hit: None,
                cached_dpi: actual_dpi,
                cached_area: Some(area),
                last_draw_us: 0,
                last_present_us: 0,
                clock: FrameClock::new(),
                pacer: None,
                cursor_polling: false,
                dragging: false,
                allow_drag_reposition: false,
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
    let now = overlay_now();
    with_state::<W, _>(hwnd, |state| {
        state.clock.is_active() || state.clock.wakeup_due(now)
    })
    .unwrap_or(false)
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

    #[test]
    fn native_host_shares_graphics_across_windows_and_trims_software_target_when_idle() {
        let _seams = super::super::test_seams::OffscreenGuard::new(96);
        let first = TestWindowGuard(create_window::<TestWindow>().unwrap());
        let second = TestWindowGuard(create_window::<TestWindow>().unwrap());
        let first_graphics =
            with_state::<TestWindow, _>(first.0, |state| Rc::clone(&state.graphics)).unwrap();
        let second_graphics =
            with_state::<TestWindow, _>(second.0, |state| Rc::clone(&state.graphics)).unwrap();
        assert!(
            Rc::ptr_eq(&first_graphics, &second_graphics),
            "同线程原生悬浮窗必须共享唯一一份 D2D/DWrite 图形资源"
        );
        redraw::<TestWindow>(first.0, overlay_now(), None);
        assert!(SharedGraphics::has_software_target_on_current_thread());
        assert!(SharedGraphics::trim_idle_current_thread());
        assert!(!SharedGraphics::has_software_target_on_current_thread());
        // 闲置释放 WARP 渲染目标后，下次重绘应无缝按需重建。
        redraw::<TestWindow>(second.0, overlay_now(), None);
        assert!(SharedGraphics::has_software_target_on_current_thread());
    }

    #[test]
    fn follow_focus_switches_monitor_while_hidden_and_stays_locked_while_visible() {
        let laptop = PxRect::new(0, 0, 1920, 1040);
        let external = PxRect::new(1920, 0, 2560, 1400);
        // 隐藏态唤起：切到鼠标所在的外接屏，并直接采用目标屏 96 DPI，不用旧隐藏窗口的 144 DPI。
        assert_eq!(
            resolve_follow_focus_layout(
                false,
                Some(laptop),
                144,
                144,
                || (external, Some(96)),
                || (laptop, Some(144)),
            ),
            (external, 96)
        );
        // 可见态说话期间鼠标移回笔记本屏：胶囊锁定在外接屏，不跨屏乱跳。
        assert_eq!(
            resolve_follow_focus_layout(
                true,
                Some(external),
                96,
                96,
                || (laptop, Some(144)),
                || (external, Some(96)),
            ),
            (external, 96)
        );
        // 可见态遭遇显示变更（cached_area 清空）：按窗口当前所在外接屏刷新，不跳回鼠标屏。
        let external_resized = PxRect::new(1920, 0, 2560, 1360);
        assert_eq!(
            resolve_follow_focus_layout(
                true,
                None,
                96,
                96,
                || (laptop, Some(144)),
                || (external_resized, Some(96)),
            ),
            (external_resized, 96)
        );
    }

    #[test]
    fn follow_focus_with_explicit_anchor_switches_monitor_and_dpi_even_while_visible() {
        let laptop = PxRect::new(0, 0, 1920, 1040);
        let external = PxRect::new(1920, 0, 2560, 1400);
        let anchor_on_external = PlacementAnchor::new(2400, 600);
        // 旧通知仍在 A 屏（144 DPI）淡出期间，在 B 屏（96 DPI）下发新鼠标锚点：
        // 必须立刻按锚点切换至 B 屏工作区与 96 DPI，避免被旧 A 屏边界钳死。
        assert_eq!(
            resolve_follow_focus_layout_with_anchor(
                true,
                Some(laptop),
                144,
                144,
                Some(anchor_on_external),
                |a| {
                    assert_eq!(a, anchor_on_external);
                    (external, Some(96))
                },
                || (laptop, Some(144)),
                || (laptop, Some(144)),
            ),
            (external, 96)
        );
        // 显式锚点所在屏未返回有效 DPI 时，回退 fallback_dpi。
        assert_eq!(
            resolve_follow_focus_layout_with_anchor(
                true,
                Some(laptop),
                144,
                120,
                Some(anchor_on_external),
                |_| (external, None),
                || (laptop, Some(144)),
                || (laptop, Some(144)),
            ),
            (external, 120)
        );
        // 无显式锚点且处于可见态（锚点未变化）时，仍保持原锁定屏，不随焦点/鼠标漂移。
        assert_eq!(
            resolve_follow_focus_layout_with_anchor(
                true,
                Some(external),
                96,
                96,
                None,
                |_| panic!("should not query anchor monitor without anchor"),
                || (laptop, Some(144)),
                || (external, Some(96)),
            ),
            (external, 96)
        );
        // 从显式锚点（副屏 B 96 DPI）切回无锚点底部模式（主屏 A 144 DPI）：
        // 即使旧窗仍在淡出（visible == true），锚点清空也必须按前景焦点屏重算工作区与 DPI。
        let sync_visible = follow_focus_sync_visible_on_anchor_change(true, None);
        assert!(!sync_visible);
        assert_eq!(
            resolve_follow_focus_layout_with_anchor(
                sync_visible,
                Some(external),
                96,
                96,
                None,
                |_| panic!("should not query anchor monitor after clearing anchor"),
                || (laptop, Some(144)),
                || (external, Some(96)),
            ),
            (laptop, 144)
        );
    }
}
