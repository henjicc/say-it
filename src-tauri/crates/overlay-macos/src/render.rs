//! 三窗共用一个渲染线程；模型、CtText、CGContext 从不离开这个线程。
use objc2::rc::autoreleasepool;
use sayit_overlay_core::{
    canvas::Canvas,
    geom::{snap_out_px, Point, PxRect, Rect, Transform},
    look::Look,
    present::MainOp,
    spec::Placement,
    window::{
        Cx, FrameClock, KeyInput, Ops, OverlayModel, PlacementAnchor, PointerModel, WindowEvent,
        WindowOp,
    },
};
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{
    mpsc::{self, Receiver, Sender},
    Arc, Mutex, OnceLock,
};
use std::time::{Duration, Instant};

use crate::{
    cg::ReusableCgCanvas,
    commit::{CommitSlot, Frame},
    ct::CtText,
    glass::{Image, MaskCache},
    screens,
};

/// 注册顺序分配的窗口编号；渲染线程与主线程各自按它索引自己的宿主表。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WindowId(pub u32);

pub(crate) struct RenderCx {
    pub now: Instant,
    pub text: CtText,
    pub look: Look,
    pub screens: Arc<screens::Screens>,
}
impl RenderCx {
    fn model(
        &self,
        placement: Placement,
        dpi: u32,
        fallback: Option<u32>,
        anchor: Option<PlacementAnchor>,
    ) -> Cx<'_, CtText> {
        let screen = (placement == Placement::FollowFocus)
            .then(|| self.screens.indicator_screen_for(fallback, anchor))
            .flatten();
        Cx {
            now: self.now,
            dpi: screen.map_or(dpi, |s| sayit_overlay_core::screen::dpi_for_scale(s.scale)),
            area: screen.map_or_else(
                || self.screens.area(),
                |s| sayit_overlay_core::screen::rect_pts_to_px(&[*s], s.visible, Some(s.id)),
            ),
            text: &self.text,
        }
    }

    fn model_for_drag_end(
        &self,
        placement: Placement,
        dpi: u32,
        fallback: Option<u32>,
        bounds: PxRect,
    ) -> (Cx<'_, CtText>, u32) {
        if placement == Placement::Free {
            let target = self.screens.screen_for_rect(bounds, fallback);
            let next_dpi = target
                .map(|s| sayit_overlay_core::screen::dpi_for_scale(s.scale).clamp(24, 768))
                .unwrap_or(dpi);
            let area = target
                .map(|s| sayit_overlay_core::screen::rect_pts_to_px(&self.screens.list, s.visible, Some(s.id)))
                .unwrap_or_default();
            (
                Cx {
                    now: self.now,
                    dpi: next_dpi,
                    area,
                    text: &self.text,
                },
                next_dpi,
            )
        } else {
            let cx = self.model(placement, dpi, fallback, None);
            let next_dpi = cx.dpi;
            (cx, next_dpi)
        }
    }
}

pub(crate) trait AnyHost {
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn deadline(&self) -> Option<Instant>;
    fn frame(&mut self, cx: &RenderCx);
    fn redraw(&mut self, cx: &RenderCx);
    /// 主线程发现上屏的帧与面板实际缩放不符：改用实际缩放重画，不经过模型的 `DpiChanged`
    /// （窗口矩形已经是物理像素，按新旧缩放之比再换算一次会把尺寸改错）。
    fn adopt_dpi(&mut self, dpi: u32, cx: &RenderCx);
    fn look(&mut self, cx: &RenderCx);
    fn window_event(&mut self, event: WindowEvent, cx: &RenderCx);
    fn drag_ended(&mut self, bounds: PxRect, epoch: u64, cx: &RenderCx) {
        let _ = epoch;
        self.window_event(WindowEvent::SystemDragEnded { bounds }, cx);
    }
}

pub(crate) type HostJob = Box<dyn FnOnce(&mut dyn AnyHost, &RenderCx) + Send>;
type Factory = Box<dyn FnOnce(&RenderCx) -> Box<dyn AnyHost> + Send>;
enum Message {
    Host(WindowId, HostJob),
    Install(WindowId, Factory),
    Look(Look),
    AreaChanged,
}
struct Mailbox {
    tx: Sender<Message>,
    rx: Mutex<Option<Receiver<Message>>>,
}
const MAX_PENDING_JOBS_PER_WINDOW: usize = 256;

impl Mailbox {
    fn update_look(&self, look: Look) {
        // 启动前由 LOOK 保存最新值；默认关闭的 Mac 窗口不能积压外观消息。
        let running = self
            .rx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_none();
        if running {
            if self.tx.send(Message::Look(look)).is_err() {
                eprintln!("[native-overlay] overlay render thread stopped while updating look");
            }
        }
    }
}
fn mailbox() -> &'static Mailbox {
    static MAILBOX: OnceLock<Mailbox> = OnceLock::new();
    MAILBOX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        Mailbox {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    })
}

fn send(message: Message) {
    if mailbox().tx.send(message).is_err() {
        eprintln!("[native-overlay] overlay render thread stopped");
    }
}
pub(crate) fn run_on_host(id: WindowId, f: HostJob) {
    send(Message::Host(id, f));
}
pub(crate) fn install_host(id: WindowId, factory: Factory) {
    send(Message::Install(id, factory));
}
pub(crate) fn set_look(look: Look) {
    mailbox().update_look(look);
}
pub(crate) fn area_changed() {
    send(Message::AreaChanged);
}
pub(crate) fn window_event(id: WindowId, event: WindowEvent) {
    run_on_host(id, Box::new(move |host, cx| host.window_event(event, cx)));
}
pub(crate) fn drag_ended(id: WindowId, bounds: PxRect, epoch: u64) {
    run_on_host(
        id,
        Box::new(move |host, cx| host.drag_ended(bounds, epoch, cx)),
    );
}

pub(crate) fn start() {
    // 同 set_look 的存储/发送串行，避免初始外观覆盖更晚的更新。
    let look = crate::LOOK.lock().expect("overlay look poisoned");
    let rx = mailbox()
        .rx
        .lock()
        .expect("overlay mailbox poisoned")
        .take()
        .expect("overlay thread starts once");
    let initial = *look;
    std::thread::Builder::new()
        .name("overlay-render".into())
        .spawn(move || {
            raise_render_thread_qos();
            render_loop(rx, initial, screens::snapshot)
        })
        .expect("start overlay render thread");
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        screens::observe(mtm);
        area_changed();
    } else {
        dispatch2::DispatchQueue::main().exec_async(|| {
            screens::observe(objc2::MainThreadMarker::new().expect("main queue"));
            area_changed();
        });
    }
}

/// 悬浮窗的动画不能排在后台工作后面：听写一开始往往同时在加载模型、截图和识别屏幕文字，
/// 默认 QoS 的渲染线程会被挤掉几帧，动画就卡一下。这个线程每帧只做很少的工作，调高不影响别处。
fn raise_render_thread_qos() {
    // <sys/qos.h> 与 <pthread/qos.h>；libSystem 自带，不为一个调用引入 libc。
    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }
    // SAFETY: 只改调用线程自己的 QoS，参数是 SDK 定义的常量。
    let code = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    if code != 0 {
        eprintln!("[native-overlay] 调高渲染线程 QoS 失败：{code}");
    }
}

fn wait_duration(deadlines: impl Iterator<Item = Instant>, now: Instant) -> Option<Duration> {
    deadlines
        .min()
        .map(|deadline| deadline.saturating_duration_since(now))
}

fn render_loop(rx: Receiver<Message>, look: Look, screens: fn() -> Arc<screens::Screens>) {
    let mut hosts: BTreeMap<WindowId, Box<dyn AnyHost>> = BTreeMap::new();
    let mut pending: BTreeMap<WindowId, Vec<HostJob>> = BTreeMap::new();
    // 屏幕信息在主线程采集，可能晚于第一个窗口的注册（例如注册发生在主线程的一次调用里）。
    // 等它到了再建宿主：模型一开始就拿到所在屏的缩放，而不是按 96 建好之后再也没人纠正。
    let mut waiting: Vec<(WindowId, Factory)> = Vec::new();
    let mut cx = RenderCx {
        now: Instant::now(),
        text: CtText::default(),
        look,
        screens: screens(),
    };
    loop {
        let wait = wait_duration(
            hosts.values().filter_map(|h| h.deadline()),
            Instant::now(),
        );
        let message = match wait {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            },
        };
        autoreleasepool(|_| {
            cx.now = Instant::now();
            cx.screens = screens();
            match message {
                Some(Message::Host(id, f)) => match hosts.get_mut(&id) {
                    Some(host) => f(host.as_mut(), &cx),
                    None => {
                        let queue = pending.entry(id).or_default();
                        if queue.len() >= MAX_PENDING_JOBS_PER_WINDOW {
                            let overflow = queue.len() - MAX_PENDING_JOBS_PER_WINDOW + 1;
                            queue.drain(..overflow);
                        }
                        queue.push(f);
                    }
                },
                Some(Message::Install(id, factory)) => waiting.push((id, factory)),
                Some(Message::Look(look)) => {
                    cx.look = look;
                    for host in hosts.values_mut() {
                        host.look(&cx);
                    }
                }
                Some(Message::AreaChanged) => {
                    for host in hosts.values_mut() {
                        host.window_event(WindowEvent::AreaChanged, &cx);
                    }
                }
                None => {}
            }
            if !cx.screens.list.is_empty() {
                for (id, factory) in waiting.drain(..) {
                    assert!(!hosts.contains_key(&id), "overlay host registered twice");
                    let mut host = factory(&cx);
                    host.look(&cx);
                    for f in pending.remove(&id).unwrap_or_default() {
                        f(host.as_mut(), &cx);
                    }
                    hosts.insert(id, host);
                }
            }
            // 即使消息一直到达，已到期的帧仍须执行，不能等通道空闲。
            for host in hosts.values_mut() {
                if host.deadline().is_some_and(|d| d <= cx.now) {
                    host.frame(&cx);
                }
            }
        });
    }
}

pub(crate) struct Host<M: OverlayModel<CtText>> {
    pub model: M,
    pub hit: Arc<Mutex<<M::Pointer as PointerModel>::Hit>>,
    pub slot: Arc<CommitSlot>,
    clock: FrameClock,
    cursor_poll_at: Option<Instant>,
    dpi: u32,
    mask: MaskCache,
    canvas: Option<ReusableCgCanvas>,
    /// 最近一次绘制产出的位图与玻璃遮罩，供静态出入场过渡帧零重绘复用。
    last_frame: Option<(PxRect, u32, Image, Option<Image>)>,
    surface_dirty: bool,
    drag_epoch: u64,
    action: fn(M::Action),
}

impl<M: OverlayModel<CtText> + 'static> Host<M> {
    pub fn new(
        id: WindowId,
        placement: Placement,
        model: M,
        dpi: u32,
        action: fn(M::Action),
    ) -> Self {
        Self {
            hit: Arc::new(Mutex::new(model.hit())),
            model,
            slot: Arc::new(CommitSlot::new(id, placement)),
            clock: FrameClock::new(),
            cursor_poll_at: None,
            dpi: dpi.clamp(24, 768),
            mask: MaskCache::default(),
            canvas: None,
            last_frame: None,
            surface_dirty: true,
            drag_epoch: 0,
            action,
        }
    }

    fn model_cx<'a>(&self, cx: &'a RenderCx) -> Cx<'a, CtText> {
        cx.model(
            self.slot.placement,
            self.dpi,
            self.slot.snapshot().screen,
            self.model.placement_anchor(),
        )
    }

    pub fn apply(&mut self, command: M::Command, cx: &RenderCx) {
        self.surface_dirty = true;
        let model_cx = self.model_cx(cx);
        let ops = self.model.apply(command, &model_cx);
        self.execute(ops, cx);
    }
    /// 声明可取得键盘焦点；只在 `attach` 之前调用，此时提交槽还没有共享出去。
    pub fn focusable(mut self, focusable: bool) -> Self {
        Arc::get_mut(&mut self.slot)
            .expect("commit slot shared before attach")
            .focusable = focusable;
        self
    }
    /// 声明建窗时的初始点击穿透状态；只在 `attach` 之前调用。
    pub fn click_through(mut self, click_through: bool) -> Self {
        Arc::get_mut(&mut self.slot)
            .expect("commit slot shared before attach")
            .click_through = click_through;
        self
    }
    pub fn key(&mut self, input: KeyInput, cx: &RenderCx) {
        self.surface_dirty = true;
        let model_cx = self.model_cx(cx);
        let ops = self.model.key(input, &model_cx);
        self.execute(ops, cx);
    }
    pub fn wheel(&mut self, point: Point, lines: f32, cx: &RenderCx) {
        self.surface_dirty = true;
        let model_cx = self.model_cx(cx);
        let ops = self.model.wheel(point, lines, &model_cx);
        self.execute(ops, cx);
    }
    /// AppKit 与 PointerModel 在主线程创建，模型与命中快照先在渲染线程创建。
    pub fn attach(&self) {
        crate::commit::attach(
            self.slot.clone(),
            crate::input::PointerBridge::<M::Pointer>::factory(self, self.action),
        );
    }
    pub fn input(&mut self, input: <M::Pointer as PointerModel>::Input, cx: &RenderCx) {
        self.surface_dirty = true;
        let model_cx = self.model_cx(cx);
        let ops = self.model.input(input, &model_cx);
        self.execute(ops, cx);
    }
    fn sync_hit(&self) {
        *self.hit.lock().expect("overlay hit poisoned") = self.model.hit();
    }
    fn execute(&mut self, ops: Ops<M::Action>, cx: &RenderCx) {
        self.sync_hit();
        for op in ops {
            match op {
                WindowOp::Redraw => self.redraw(cx),
                WindowOp::Hide => {
                    self.canvas = None;
                    self.last_frame = None;
                    self.mask.clear();
                    self.surface_dirty = true;
                    self.slot.push(MainOp::Hide);
                }
                WindowOp::RaiseTopmost => self.slot.push(MainOp::RaiseTopmost),
                WindowOp::SetBounds(r) => self
                    .slot
                    .push_with_epoch(MainOp::SetBounds(r), self.drag_epoch),
                WindowOp::MoveTo { x, y } => self
                    .slot
                    .push_with_epoch(MainOp::MoveTo { x, y }, self.drag_epoch),
                WindowOp::SetInteractive(value) => self.slot.push(MainOp::SetInteractive(value)),
                WindowOp::Action(action) => (self.action)(action),
                WindowOp::Focus => self.slot.push(MainOp::Focus),
                WindowOp::TrackMouseLeave => {}
                WindowOp::BeginSystemDrag => {
                    panic!("system drag belongs to the main-thread pointer bridge")
                }
            }
        }
        let want_frames = self.model.wants_frames(cx.now);
        self.clock.sync(want_frames);
        let wakeup = (!want_frames)
            .then(|| self.model.next_wakeup(cx.now))
            .flatten();
        self.clock.sync_wakeup(wakeup);
        if self.model.wants_cursor_poll() {
            if self.cursor_poll_at.is_none() {
                self.cursor_poll_at = Some(cx.now + sayit_overlay_core::window::CURSOR_POLL_INTERVAL);
            }
        } else {
            self.cursor_poll_at = None;
        }
    }
    fn redraw(&mut self, cx: &RenderCx) {
        let fallback = self.slot.snapshot().screen;
        let anchor = self.model.placement_anchor();
        let Some(mut spec) = self
            .model
            .prepare_frame(&cx.model(self.slot.placement, self.dpi, fallback, anchor))
        else {
            return;
        };
        let follow = self.slot.placement == Placement::FollowFocus;
        let screen = follow
            .then(|| cx.screens.indicator_screen_for(fallback, anchor).copied())
            .flatten();
        if follow {
            let Some(screen) = screen else { return };
            // 仅默认底部锚定需要由宿主覆写为整屏水平居中并避让底部 Dock；指针锚定保留模型坐标。
            if anchor.is_none() {
                spec.bounds = screens::indicator_placement(&screen, spec.bounds);
            }
        }
        let Some((crop, bounds)) =
            content_frame(spec.bounds, self.model.content_bounds(), spec.dpi)
        else {
            eprintln!("overlay: invalid frame geometry");
            return;
        };
        // prepare_frame 可能刷新布局命中区；须在主线程收到 Present 前写入，
        // 避免主线程提交帧后同步光标时读到上一帧的旧命中快照。
        self.sync_hit();
        let alpha = if spec.alpha.is_finite() {
            spec.alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !self.surface_dirty && self.model.is_static_transition() {
            if let Some((cached_crop, cached_dpi, image, mask)) = &self.last_frame {
                if *cached_crop == crop && *cached_dpi == spec.dpi {
                    self.slot.push(MainOp::Present(Frame {
                        image: image.clone(),
                        mask: mask.clone(),
                        bounds,
                        layout: spec.bounds,
                        offset: (crop.x, crop.y),
                        dpi: spec.dpi,
                        alpha,
                        look: cx.look,
                        screen,
                        follow_focus_anchor: follow.then_some(anchor).flatten(),
                        drag_epoch: self.drag_epoch,
                    }));
                    return;
                }
            }
        }
        let scale = spec.dpi as f64 / 96.0;
        let Some(backing) = ReusableCgCanvas::ensure(
            &mut self.canvas,
            crop.width as u32,
            crop.height as u32,
            scale,
        ) else {
            eprintln!("overlay: bitmap allocation failed");
            return;
        };
        {
            let mut canvas = backing.draw(&cx.text);
            canvas.concat_transform(Transform {
                scale: 1.0,
                dx: -(crop.x as f32) / scale as f32,
                dy: -(crop.y as f32) / scale as f32,
            });
            self.model.draw(&mut canvas, cx.now);
        }
        let image = Image(backing.snapshot());
        let mask = if cx.look.glass.is_some() {
            self.mask.get(self.model.glass(), crop, spec.dpi)
        } else {
            None
        };
        self.last_frame = Some((crop, spec.dpi, image.clone(), mask.clone()));
        self.surface_dirty = false;
        self.slot.push(MainOp::Present(Frame {
            image,
            mask,
            bounds,
            layout: spec.bounds,
            offset: (crop.x, crop.y),
            dpi: spec.dpi,
            alpha,
            look: cx.look,
            screen,
            follow_focus_anchor: follow.then_some(anchor).flatten(),
            drag_epoch: self.drag_epoch,
        }));
    }
}

fn content_frame(layout: PxRect, content: Option<Rect>, dpi: u32) -> Option<(PxRect, PxRect)> {
    if !(24..=768).contains(&dpi) || layout.width <= 0 || layout.height <= 0 {
        return None;
    }
    let crop = if let Some(r) = content {
        if ![r.left, r.top, r.right, r.bottom]
            .into_iter()
            .all(f32::is_finite)
            || r.width() <= 0.0
            || r.height() <= 0.0
            || [r.left, r.top, r.right, r.bottom]
                .into_iter()
                .any(|v| v.abs() > 1.0e6)
        {
            return None;
        }
        snap_out_px(r, dpi)
    } else {
        PxRect::new(0, 0, layout.width, layout.height)
    };
    if !crate::glass::valid_bitmap(crop.width, crop.height) {
        return None;
    }
    Some((
        crop,
        PxRect::new(
            layout.x.checked_add(crop.x)?,
            layout.y.checked_add(crop.y)?,
            crop.width,
            crop.height,
        ),
    ))
}

impl<M: OverlayModel<CtText> + 'static> AnyHost for Host<M> {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn deadline(&self) -> Option<Instant> {
        match (self.clock.next_deadline(), self.cursor_poll_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
    fn frame(&mut self, cx: &RenderCx) {
        let model_cx = self.model_cx(cx);
        if self.cursor_poll_at.is_some_and(|at| at <= cx.now) {
            self.cursor_poll_at = None;
            if let Some(screen) = crate::screens::cursor_px() {
                let ops = self.model.on_cursor_poll(screen, &model_cx);
                if ops.iter().any(|op| matches!(op, WindowOp::Redraw)) {
                    self.surface_dirty = true;
                }
                self.execute(ops, cx);
            } else if self.model.wants_cursor_poll() {
                self.cursor_poll_at =
                    Some(cx.now + sayit_overlay_core::window::CURSOR_POLL_INTERVAL);
            }
        }
        let clock_due = self.clock.next_deadline().is_some_and(|d| d <= cx.now);
        if clock_due {
            self.clock.clear_wakeup();
            let dt = self.clock.delta(cx.now);
            let ops = self.model.on_frame(dt, &model_cx);
            self.execute(ops, cx);
        }
    }
    fn redraw(&mut self, cx: &RenderCx) {
        self.surface_dirty = true;
        self.execute(vec![WindowOp::Redraw], cx);
    }
    fn adopt_dpi(&mut self, dpi: u32, cx: &RenderCx) {
        self.dpi = dpi.clamp(24, 768);
        self.surface_dirty = true;
        self.execute(vec![WindowOp::Redraw], cx);
    }
    fn look(&mut self, cx: &RenderCx) {
        self.surface_dirty = true;
        let ops = self.model.set_look(&cx.look);
        self.execute(ops, cx);
    }
    fn window_event(&mut self, event: WindowEvent, cx: &RenderCx) {
        if let WindowEvent::DpiChanged { dpi, .. } = event {
            self.dpi = dpi.clamp(24, 768);
        }
        self.surface_dirty = true;
        let ops = if let WindowEvent::SystemDragEnded { bounds } = event {
            let (model_cx, next_dpi) = cx.model_for_drag_end(
                self.slot.placement,
                self.dpi,
                self.slot.snapshot().screen,
                bounds,
            );
            self.dpi = next_dpi;
            self.model.window_event(event, &model_cx)
        } else {
            let model_cx = self.model_cx(cx);
            self.model.window_event(event, &model_cx)
        };
        self.execute(ops, cx);
    }
    fn drag_ended(&mut self, bounds: PxRect, epoch: u64, cx: &RenderCx) {
        self.drag_epoch = self.drag_epoch.max(epoch);
        self.window_event(WindowEvent::SystemDragEnded { bounds }, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayit_overlay_core::{
        geom::{Color, Point},
        window::{FrameSpec, PointerEvent, PointerStep},
    };
    use std::{cell::RefCell, convert::Infallible, rc::Rc};

    #[derive(Default)]
    struct TestPointer;
    impl PointerModel for TestPointer {
        type Hit = u32;
        type Input = ();
        type Action = Infallible;
        fn event(&mut self, _: PointerEvent, _: &u32) -> Vec<PointerStep<Infallible, ()>> {
            Vec::new()
        }
    }
    struct TestModel {
        hit: u32,
        trace: Rc<RefCell<Vec<&'static str>>>,
    }
    impl OverlayModel<CtText> for TestModel {
        type Command = Ops<Infallible>;
        type Action = Infallible;
        type Pointer = TestPointer;
        fn apply(&mut self, ops: Self::Command, _: &Cx<'_, CtText>) -> Ops<Infallible> {
            self.hit += 1;
            self.trace.borrow_mut().push("apply");
            ops
        }
        fn input(&mut self, _: (), _: &Cx<'_, CtText>) -> Ops<Infallible> {
            Vec::new()
        }
        fn window_event(&mut self, _: WindowEvent, _: &Cx<'_, CtText>) -> Ops<Infallible> {
            Vec::new()
        }
        fn set_look(&mut self, _: &Look) -> Ops<Infallible> {
            Vec::new()
        }
        fn on_frame(&mut self, _: f32, _: &Cx<'_, CtText>) -> Ops<Infallible> {
            Vec::new()
        }
        fn wants_frames(&self, _: Instant) -> bool {
            self.hit > 0
        }
        fn prepare_frame(&mut self, _: &Cx<'_, CtText>) -> Option<FrameSpec> {
            self.hit += 10;
            self.trace.borrow_mut().push("prepare");
            Some(FrameSpec {
                bounds: PxRect::new(100, 200, 100, 100),
                dpi: 192,
                alpha: 0.5,
            })
        }
        fn draw<C: Canvas<Text = CtText>>(&self, canvas: &mut C, _: Instant) {
            self.trace.borrow_mut().push("draw");
            canvas.fill_circle(Point::new(10.0, 10.0), 4.0, Color::new(1.0, 0.0, 0.0, 1.0));
        }
        fn hit(&self) -> u32 {
            self.hit
        }
        fn content_bounds(&self) -> Option<Rect> {
            Some(Rect::new(5.0, 5.0, 15.0, 15.0))
        }
    }
    #[test]
    fn host_executes_core_model_ops_in_order_and_publishes_hit_without_a_main_thread() {
        let _guard = crate::cg::cg_test_lock();
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut host = Host::new(
            WindowId(0),
            Placement::Free,
            TestModel {
                hit: 0,
                trace: trace.clone(),
            },
            192,
            |never| match never {},
        );
        let cx = RenderCx {
            now: Instant::now(),
            text: CtText::default(),
            look: Look::MACOS_DEFAULT,
            screens: Arc::new(screens::Screens::default()),
        };
        host.apply(
            vec![
                WindowOp::Redraw,
                WindowOp::Hide,
                WindowOp::Redraw,
                WindowOp::SetInteractive(false),
                WindowOp::MoveTo { x: 3, y: 4 },
                WindowOp::RaiseTopmost,
            ],
            &cx,
        );
        assert_eq!(
            &*trace.borrow(),
            &["apply", "prepare", "draw", "prepare", "draw"]
        );
        // apply(+1) 与两次 prepare_frame(+10 each) 的最新命中值须在 Present 入队前同步完成。
        assert_eq!(*host.hit.lock().unwrap(), 21);
        assert!(host.deadline().is_some());
        // 假 Presenter 只消费提交，测试线程从不创建 AppKit 窗口。
        let ops = host.slot.take_for_test();
        assert!(matches!(
            ops.as_slice(),
            [
                MainOp::Hide,
                MainOp::Present(_),
                MainOp::SetInteractive(false),
                MainOp::MoveTo { x: 3, y: 4 },
                MainOp::RaiseTopmost
            ]
        ));
        let MainOp::Present(frame) = &ops[1] else {
            unreachable!()
        };
        assert_eq!(frame.bounds, PxRect::new(110, 210, 20, 20));
        assert_eq!(frame.offset, (10, 10));
        assert_eq!(
            objc2_core_graphics::CGImage::width(Some(&frame.image.0)),
            20
        );
        // 最后一次隐藏不能被更早的 Present 越过。
        host.apply(vec![WindowOp::Redraw, WindowOp::Hide], &cx);
        assert!(matches!(
            host.slot.take_for_test().as_slice(),
            [MainOp::Present(_), MainOp::Hide]
        ));
    }
    #[test]
    fn scheduler_uses_earliest_deadline_without_delaying_overdue_frames() {
        let now = Instant::now();
        assert_eq!(wait_duration([].into_iter(), now), None);
        assert_eq!(
            wait_duration(
                [
                    now + Duration::from_millis(32),
                    now + Duration::from_millis(16)
                ]
                .into_iter(),
                now
            ),
            Some(Duration::from_millis(16))
        );
        assert_eq!(
            wait_duration([now - Duration::from_millis(1)].into_iter(), now),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn look_updates_do_not_accumulate_before_start() {
        let (tx, rx) = mpsc::channel();
        let mailbox = Mailbox {
            tx,
            rx: Mutex::new(Some(rx)),
        };
        mailbox.update_look(Look::MACOS_DEFAULT);
        mailbox.update_look(Look::MACOS_DEFAULT);
        let rx = mailbox.rx.lock().unwrap().take().unwrap();
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        mailbox.update_look(Look::MACOS_DEFAULT);
        assert!(matches!(
            rx.try_recv(),
            Ok(Message::Look(Look::MACOS_DEFAULT))
        ));
    }

    #[test]
    fn renderer_replays_early_commands_and_services_due_frames_before_the_next_message() {
        struct ScheduledHost {
            trace: Arc<Mutex<Vec<&'static str>>>,
            next: Option<Instant>,
        }
        impl AnyHost for ScheduledHost {
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
            fn deadline(&self) -> Option<Instant> {
                self.next
            }
            fn frame(&mut self, _: &RenderCx) {
                self.trace.lock().unwrap().push("frame");
                self.next = None;
            }
            fn redraw(&mut self, _: &RenderCx) {}
            fn adopt_dpi(&mut self, _: u32, _: &RenderCx) {}
            fn look(&mut self, _: &RenderCx) {
                self.trace.lock().unwrap().push("look");
            }
            fn window_event(&mut self, _: WindowEvent, _: &RenderCx) {}
        }
        let (tx, rx) = mpsc::channel();
        let trace = Arc::new(Mutex::new(Vec::new()));
        for label in ["first", "second"] {
            tx.send(Message::Host(
                WindowId(0),
                Box::new(move |host, _| {
                    let host = host.as_any_mut().downcast_mut::<ScheduledHost>().unwrap();
                    host.trace.lock().unwrap().push(label);
                }),
            ))
            .ok()
            .unwrap();
        }
        let host_trace = trace.clone();
        tx.send(Message::Install(
            WindowId(0),
            Box::new(move |cx| {
                host_trace.lock().unwrap().push("install");
                Box::new(ScheduledHost {
                    trace: host_trace,
                    next: Some(cx.now - Duration::from_millis(1)),
                })
            }),
        ))
        .ok()
        .unwrap();
        tx.send(Message::Look(Look::MACOS_DEFAULT)).ok().unwrap();
        drop(tx);
        std::thread::spawn(move || render_loop(rx, Look::MACOS_DEFAULT, one_screen))
            .join()
            .unwrap();
        assert_eq!(
            &*trace.lock().unwrap(),
            &["install", "look", "first", "second", "frame", "look"]
        );
    }

    fn one_screen() -> Arc<screens::Screens> {
        Arc::new(screens::Screens {
            list: vec![sayit_overlay_core::screen::ScreenInfo {
                id: 1,
                frame: Default::default(),
                visible: Default::default(),
                scale: 2.0,
            }],
            main: Some(1),
            primary_height: 0.0,
        })
    }

    #[test]
    fn hosts_are_built_only_after_screen_info_arrives() {
        use std::sync::atomic::{AtomicU32, Ordering};
        struct IdleHost;
        impl AnyHost for IdleHost {
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
            fn deadline(&self) -> Option<Instant> {
                None
            }
            fn frame(&mut self, _: &RenderCx) {}
            fn redraw(&mut self, _: &RenderCx) {}
            fn adopt_dpi(&mut self, _: u32, _: &RenderCx) {}
            fn look(&mut self, _: &RenderCx) {}
            fn window_event(&mut self, _: WindowEvent, _: &RenderCx) {}
        }
        // 循环启动时和处理注册那一轮都还没有屏幕信息，之后才有。
        static CALLS: AtomicU32 = AtomicU32::new(0);
        fn screens_after_two_calls() -> Arc<screens::Screens> {
            if CALLS.fetch_add(1, Ordering::AcqRel) < 2 {
                Arc::new(screens::Screens::default())
            } else {
                one_screen()
            }
        }
        let (tx, rx) = mpsc::channel();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        // 注册早于屏幕信息：此时建宿主只能按 96 dpi，Retina 上尺寸会算错。
        tx.send(Message::Install(
            WindowId(0),
            Box::new(move |cx| {
                record.lock().unwrap().push(cx.screens.list.len());
                Box::new(IdleHost)
            }),
        ))
        .ok()
        .unwrap();
        tx.send(Message::AreaChanged).ok().unwrap();
        drop(tx);
        std::thread::spawn(move || render_loop(rx, Look::MACOS_DEFAULT, screens_after_two_calls))
            .join()
            .unwrap();
        assert_eq!(&*seen.lock().unwrap(), &[1]);
    }
    #[test]
    fn content_fit_preserves_layout_origin_and_pixel_alignment() {
        let (crop, bounds) = content_frame(
            PxRect::new(100, 200, 400, 600),
            Some(Rect::new(1.25, 10.25, 80.5, 60.75)),
            192,
        )
        .unwrap();
        assert_eq!(crop, PxRect::new(2, 20, 159, 102));
        assert_eq!(bounds, PxRect::new(102, 220, 159, 102));
        assert!(content_frame(
            PxRect::new(i32::MAX, 0, 400, 600),
            Some(Rect::new(10.0, 0.0, 30.0, 20.0)),
            192
        )
        .is_none());
        assert!(content_frame(
            PxRect::new(0, 0, 400, 600),
            Some(Rect::new(f32::NAN, 0.0, 1.0, 1.0)),
            192
        )
        .is_none());
    }

    #[test]
    fn cross_display_drag_ended_updates_dpi_and_frame_drag_epoch() {
        let _guard = crate::cg::cg_test_lock();
        struct ProbeModel {
            seen_dpi: Arc<Mutex<Vec<u32>>>,
            seen_area: Arc<Mutex<Vec<PxRect>>>,
        }
        impl OverlayModel<CtText> for ProbeModel {
            type Command = ();
            type Action = Infallible;
            type Pointer = TestPointer;
            fn apply(&mut self, _: (), _: &Cx<'_, CtText>) -> Ops<Infallible> {
                Vec::new()
            }
            fn input(&mut self, _: (), _: &Cx<'_, CtText>) -> Ops<Infallible> {
                Vec::new()
            }
            fn set_look(&mut self, _: &Look) -> Ops<Infallible> {
                Vec::new()
            }
            fn on_frame(&mut self, _: f32, _: &Cx<'_, CtText>) -> Ops<Infallible> {
                Vec::new()
            }
            fn wants_frames(&self, _: Instant) -> bool {
                false
            }
            fn hit(&self) -> u32 {
                0
            }
            fn window_event(
                &mut self,
                event: WindowEvent,
                cx: &Cx<'_, CtText>,
            ) -> Ops<Infallible> {
                if matches!(event, WindowEvent::SystemDragEnded { .. }) {
                    self.seen_dpi.lock().unwrap().push(cx.dpi);
                    self.seen_area.lock().unwrap().push(cx.area);
                    return vec![WindowOp::Redraw];
                }
                Vec::new()
            }
            fn prepare_frame(&mut self, cx: &Cx<'_, CtText>) -> Option<FrameSpec> {
                Some(FrameSpec {
                    bounds: PxRect::new(cx.area.x, cx.area.y, 120, 40),
                    dpi: cx.dpi,
                    alpha: 1.0,
                })
            }
            fn draw<C: Canvas<Text = CtText>>(&self, _: &mut C, _: Instant) {}
        }
        let seen_dpi = Arc::new(Mutex::new(Vec::new()));
        let seen_area = Arc::new(Mutex::new(Vec::new()));
        let mut host = Host::new(
            WindowId(7),
            Placement::Free,
            ProbeModel {
                seen_dpi: seen_dpi.clone(),
                seen_area: seen_area.clone(),
            },
            192,
            |_| {},
        );
        let screens = Arc::new(screens::Screens {
            list: vec![
                sayit_overlay_core::screen::ScreenInfo {
                    id: 1,
                    frame: sayit_overlay_core::screen::QRect {
                        x: 0.0,
                        y: 0.0,
                        width: 1512.0,
                        height: 982.0,
                    },
                    visible: sayit_overlay_core::screen::QRect {
                        x: 0.0,
                        y: 25.0,
                        width: 1512.0,
                        height: 957.0,
                    },
                    scale: 2.0,
                },
                sayit_overlay_core::screen::ScreenInfo {
                    id: 2,
                    frame: sayit_overlay_core::screen::QRect {
                        x: 1512.0,
                        y: 0.0,
                        width: 1920.0,
                        height: 1080.0,
                    },
                    visible: sayit_overlay_core::screen::QRect {
                        x: 1512.0,
                        y: 25.0,
                        width: 1920.0,
                        height: 1055.0,
                    },
                    scale: 1.0,
                },
            ],
            primary_height: 982.0,
            main: Some(1),
        });
        let cx = RenderCx {
            now: Instant::now(),
            text: CtText::default(),
            look: Look::MACOS_DEFAULT,
            screens,
        };
        let epoch = host.slot.begin_drag();
        // 模拟 `publish_geometry()` 已把窗口松手时所在的外接屏 id=2 写入 mirror.screen，
        // 即使落点坐标位于主屏(2x)与外接屏(1x)的 DesktopPx 重叠区，也能精确消歧到外接屏。
        host.slot.mirror.lock().unwrap().screen = Some(2);
        let ext_rect = sayit_overlay_core::screen::screen_px_rect(&cx.screens.list[1]);
        let dropped = PxRect::new(ext_rect.x + 100, ext_rect.y + 100, 120, 40);
        host.drag_ended(dropped, epoch, &cx);
        assert_eq!(&*seen_dpi.lock().unwrap(), &[96]);
        assert_eq!(host.dpi, 96);
        assert_eq!(
            seen_area.lock().unwrap().as_slice(),
            &[PxRect::new(1512, 25, 1920, 1055)]
        );
        let ops = host.slot.take_for_test();
        assert!(matches!(
            ops.as_slice(),
            [MainOp::Present(frame)] if frame.dpi == 96 && frame.drag_epoch == epoch
        ));
    }
}
