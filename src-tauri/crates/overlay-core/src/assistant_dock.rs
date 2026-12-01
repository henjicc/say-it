//! 语音助手多气泡挂起停靠栏：贴屏幕边缘纵向堆叠的轻盈单行胶囊，外加底部圆形 `+` 按钮。
//!
//! 仅在存在「已挂起」会话时显示；支持按住任意气泡或 `+` 按钮自由拖动位置，短按展开或新建；
//! 入场/退场带贴边滑入滑出动效，新增/移除气泡平滑重排，悬停轻微内移并淡入关闭按钮。

use crate::anim::{approach, ease_in_out_cubic, ease_out_cubic, Transition};
use crate::canvas::{Canvas, SvgIcon, TextEngine};
use crate::geom::{Color, Point, PxRect, Rect, Shape, Stroke, Transform};
use crate::look::{Look, Profile, Tone};
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::*;
use std::time::Instant;

const PILL_WIDTH: f32 = 212.0;
const PILL_HEIGHT: f32 = 38.0;
const PILL_RADIUS: f32 = 19.0;
const PILL_GAP: f32 = 8.0;
const ADD_SIZE: f32 = 34.0;
/// 四周透明留白（DIP）：为柔和扩散阴影（约 12 DIP）与悬停微移留足余量，绝不裁切阴影外缘。
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 14.0;
const EDGE: f32 = 14.0;
const ENTER_SLIDE_DIP: f32 = 24.0;
const HOVER_SHIFT_DIP: f32 = 3.0;
const MAX_BUBBLES: usize = 5;

const ID_NEW: u16 = 100;
const ID_PILL_BASE: u16 = 10;
const ID_CLOSE_BASE: u16 = 50;

const PLUS_ICON: SvgIcon = SvgIcon {
    key: "dock-plus",
    d: "M12 5v14M5 12h14",
};
const CLOSE_ICON: SvgIcon = SvgIcon {
    key: "dock-close",
    d: "M18 6L6 18M6 6l12 12",
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockStatus {
    #[default]
    Idle,
    Running,
    Done,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockBubble {
    pub id: String,
    pub title: String,
    pub step: String,
    pub status: DockStatus,
    pub unread: bool,
    pub expanded: bool,
    /// 为 true 时保留槽位排版但不绘制，等待回答窗飞入落位后瞬间无缝交接。
    pub hidden: bool,
}

/// 计算停靠栏在默认贴右布局下的窗口屏幕矩形（DesktopPx）。
pub fn default_dock_bounds(work: PxRect, bubble_count: usize, scale: f64) -> PxRect {
    let s = scale.max(1.0);
    let n = bubble_count.clamp(1, MAX_BUBBLES);
    let dip_w = PILL_WIDTH + PAD_X * 2.0;
    let pills_h = n as f32 * PILL_HEIGHT + (n.saturating_sub(1)) as f32 * PILL_GAP;
    let dip_h = PAD_Y * 2.0 + pills_h + PILL_GAP + ADD_SIZE;
    let width = (f64::from(dip_w) * s).round() as i32;
    let height = (f64::from(dip_h) * s).round() as i32;
    let edge = (f64::from(EDGE) * s).round() as i32;
    if work.width > 0 && work.height > 0 {
        let max_x = (work.right() - width - edge).max(work.x + edge);
        let max_y = (work.bottom() - height - edge).max(work.y + edge);
        let preferred_y = work.y + ((work.height - height) as f32 * 0.42).round() as i32;
        PxRect::new(max_x, preferred_y.clamp(work.y + edge, max_y), width, height)
    } else {
        PxRect::new(0, 0, width, height)
    }
}

/// 根据停靠栏窗口屏幕矩形，计算第 `slot` 条胶囊的精确屏幕矩形（DesktopPx）。
pub fn dock_pill_screen_rect(dock_bounds: PxRect, slot: usize, scale: f64) -> PxRect {
    let s = scale.max(1.0);
    let x = dock_bounds.x + (f64::from(PAD_X) * s).round() as i32;
    let y = dock_bounds.y
        + (f64::from(PAD_Y + slot as f32 * (PILL_HEIGHT + PILL_GAP)) * s).round() as i32;
    let w = (f64::from(PILL_WIDTH) * s).round() as i32;
    let h = (f64::from(PILL_HEIGHT) * s).round() as i32;
    PxRect::new(x, y, w, h)
}

/// 停靠栏尚未出现时，按默认贴右布局预先计算第 `slot` 条胶囊的精确落点（DesktopPx）。
pub fn default_dock_pill_screen_rect(
    work: PxRect,
    bubble_count: usize,
    slot: usize,
    scale: f64,
) -> PxRect {
    dock_pill_screen_rect(default_dock_bounds(work, bubble_count, scale), slot, scale)
}

/// 预测挂起栏在拥有 `new_count` 条气泡后，第 `slot` 条胶囊的精确屏幕矩形（同时兼容默认贴右与用户拖动位置）。
pub fn predict_dock_pill_screen_rect(
    prev_bounds: Option<PxRect>,
    prev_count: usize,
    work: PxRect,
    new_count: usize,
    slot: usize,
    scale: f64,
) -> PxRect {
    let default_new = default_dock_bounds(work, new_count, scale);
    let Some(prev) = prev_bounds else {
        return dock_pill_screen_rect(default_new, slot, scale);
    };
    if prev_count > 0 {
        let default_prev = default_dock_bounds(work, prev_count, scale);
        if (prev.x - default_prev.x).abs() <= 2 && (prev.y - default_prev.y).abs() <= 2 {
            return dock_pill_screen_rect(default_new, slot, scale);
        }
    }
    let s = scale.max(1.0);
    let edge = (f64::from(EDGE) * s).round() as i32;
    let bounds = if work.width > 0 && work.height > 0 {
        let max_x = (work.right() - default_new.width - edge).max(work.x + edge);
        let max_y = (work.bottom() - default_new.height - edge).max(work.y + edge);
        PxRect::new(
            prev.x.clamp(work.x + edge, max_x),
            prev.y.clamp(work.y + edge, max_y),
            default_new.width,
            default_new.height,
        )
    } else {
        PxRect::new(prev.x, prev.y, default_new.width, default_new.height)
    };
    dock_pill_screen_rect(bounds, slot, scale)
}

#[derive(Clone, Debug, PartialEq)]
pub enum DockCommand {
    Sync {
        bubbles: Vec<DockBubble>,
        work: PxRect,
    },
    Hide,
    /// 立即隐藏停靠栏（无渐隐残留），用于最后一条气泡点击展开为回答窗时的无缝交接。
    HideImmediate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockAction {
    ToggleSession(String),
    CloseSession(String),
    NewSession,
    /// 用户拖动或定位停靠栏后的实际屏幕矩形（DesktopPx），供展开窗对齐避让。
    BoundsChanged(PxRect),
}

#[derive(Clone, Copy, Debug)]
struct BubbleAnim {
    y: f32,
    enter: f32,
    hover: f32,
}

pub struct AssistantDock<L> {
    look: Look,
    dpi: u32,
    visible: bool,
    transition: Transition,
    bubbles: Vec<DockBubble>,
    anims: Vec<BubbleAnim>,
    add_hover: f32,
    /// 悬停停靠栏时底部 `+` 按钮的显隐过渡（0 = 隐藏，1 = 展开显示）。
    add_reveal: f32,
    /// 鼠标从气泡滑过 8px 间隙去点 `+` 时的短暂滞留计时（秒），防止途中提前收起。
    add_hide_hold: f32,
    work: PxRect,
    /// 用户手动拖动后的停靠位置（DesktopPx）；未拖动时贴右侧工作区边缘。
    custom_pos: Option<(i32, i32)>,
    hover: Option<u16>,
    pressed: Option<u16>,
    epoch: Instant,
    _layout: std::marker::PhantomData<L>,
}

impl<L> AssistantDock<L> {
    pub fn new(dpi: u32, look: &Look) -> Self {
        Self {
            look: *look,
            dpi: dpi.max(1),
            visible: false,
            transition: Transition::new(false),
            bubbles: Vec::new(),
            anims: Vec::new(),
            add_hover: 0.0,
            add_reveal: 0.0,
            add_hide_hold: 0.0,
            work: PxRect::default(),
            custom_pos: None,
            hover: None,
            pressed: None,
            epoch: Instant::now(),
            _layout: std::marker::PhantomData,
        }
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn dip_width(&self) -> f32 {
        PILL_WIDTH + PAD_X * 2.0
    }

    fn dip_height(&self) -> f32 {
        let n = self.bubbles.len().min(MAX_BUBBLES);
        if n == 0 {
            return PAD_Y * 2.0 + ADD_SIZE;
        }
        let pills_h = n as f32 * PILL_HEIGHT + (n.saturating_sub(1)) as f32 * PILL_GAP;
        PAD_Y * 2.0 + pills_h + PILL_GAP + ADD_SIZE
    }

    fn target_slot_y(index: usize) -> f32 {
        PAD_Y + index as f32 * (PILL_HEIGHT + PILL_GAP)
    }

    /// 停靠栏是否偏向屏幕左半侧（决定入场滑入方向、悬停内移方向与 `+` 按钮对齐侧）。
    fn anchored_left(&self) -> bool {
        let Some((x, _)) = self.custom_pos else {
            return false;
        };
        if self.work.width <= 0 {
            return false;
        }
        let width = (self.dip_width() * self.scale()).round() as i32;
        let center_x = x + width / 2;
        center_x < self.work.x + self.work.width / 2
    }

    fn base_bounds(&self) -> PxRect {
        let scale = self.scale();
        let width = (self.dip_width() * scale).round() as i32;
        let height = (self.dip_height() * scale).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let work = self.work;
        if work.width > 0 && work.height > 0 {
            let max_x = (work.right() - width - edge).max(work.x + edge);
            let max_y = (work.bottom() - height - edge).max(work.y + edge);
            if let Some((cx, cy)) = self.custom_pos {
                let x = cx.clamp(work.x + edge, max_x);
                let y = cy.clamp(work.y + edge, max_y);
                return PxRect::new(x, y, width, height);
            }
            let x = max_x;
            let preferred_y = work.y + ((work.height - height) as f32 * 0.42).round() as i32;
            let y = preferred_y.clamp(work.y + edge, max_y);
            PxRect::new(x, y, width, height)
        } else if let Some((cx, cy)) = self.custom_pos {
            PxRect::new(cx, cy, width, height)
        } else {
            PxRect::new(0, 0, width, height)
        }
    }

    fn animated_bounds(&self) -> PxRect {
        let mut rect = self.base_bounds();
        let visual = self.transition.visual();
        if visual < 0.999 {
            let slide = ((1.0 - visual) * ENTER_SLIDE_DIP * self.scale()).round() as i32;
            if self.anchored_left() {
                rect.x -= slide;
            } else {
                rect.x += slide;
            }
        }
        rect
    }

    fn pill_rect(&self, index: usize) -> Rect {
        let anim = self.anims.get(index).copied().unwrap_or(BubbleAnim {
            y: Self::target_slot_y(index),
            enter: 1.0,
            hover: 0.0,
        });
        let enter_ease = ease_in_out_cubic(anim.enter.clamp(0.0, 1.0));
        let dir = if self.anchored_left() { -1.0 } else { 1.0 };
        let enter_dx = (1.0 - enter_ease) * 16.0 * dir;
        let hover_dx = -anim.hover * HOVER_SHIFT_DIP * dir;
        let left = PAD_X + enter_dx + hover_dx;
        Rect::new(left, anim.y, left + PILL_WIDTH, anim.y + PILL_HEIGHT)
    }

    fn close_rect(&self, index: usize) -> Rect {
        let pill = self.pill_rect(index);
        let size = 22.0;
        let top = (pill.top + pill.bottom - size) * 0.5;
        // 与右侧圆角（PILL_RADIUS = 19）同心对齐：中心落在 pill.right - 19.0。
        Rect::new(pill.right - 8.0 - size, top, pill.right - 8.0, top + size)
    }

    fn add_rect(&self) -> Rect {
        let n = self.bubbles.len().min(MAX_BUBBLES);
        let top = if n == 0 {
            PAD_Y
        } else {
            PAD_Y + n as f32 * PILL_HEIGHT + n as f32 * PILL_GAP
        };
        let left = if self.anchored_left() {
            PAD_X
        } else {
            PAD_X + PILL_WIDTH - ADD_SIZE
        };
        Rect::new(left, top, left + ADD_SIZE, top + ADD_SIZE)
    }

    fn has_running(&self) -> bool {
        self.bubbles.iter().any(|b| b.status == DockStatus::Running)
    }

    fn has_unread_done(&self) -> bool {
        self.bubbles
            .iter()
            .any(|b| b.status == DockStatus::Done && b.unread)
    }

    fn hovered_pill_index(&self) -> Option<usize> {
        let id = self.hover?;
        if (ID_PILL_BASE..ID_PILL_BASE + MAX_BUBBLES as u16).contains(&id) {
            Some((id - ID_PILL_BASE) as usize)
        } else if (ID_CLOSE_BASE..ID_CLOSE_BASE + MAX_BUBBLES as u16).contains(&id) {
            Some((id - ID_CLOSE_BASE) as usize)
        } else {
            None
        }
    }

    fn anims_settled(&self) -> bool {
        let hovered_idx = self.hovered_pill_index();
        let add_target = if self.hover == Some(ID_NEW) { 1.0 } else { 0.0 };
        let reveal_target = if self.hover.is_some() || self.add_hide_hold > 0.0 {
            1.0
        } else {
            0.0
        };
        if (self.add_hover - add_target).abs() > 0.01
            || (self.add_reveal - reveal_target).abs() > 0.01
            || (self.hover.is_none() && self.add_hide_hold > 0.0)
        {
            return false;
        }
        for (idx, anim) in self.anims.iter().enumerate() {
            let target_y = Self::target_slot_y(idx);
            let target_hover = if hovered_idx == Some(idx) { 1.0 } else { 0.0 };
            if (anim.y - target_y).abs() > 0.25
                || (1.0 - anim.enter).abs() > 0.01
                || (anim.hover - target_hover).abs() > 0.01
            {
                return false;
            }
        }
        true
    }

    fn sync_anims(&mut self, prev_bubbles: &[DockBubble], prev_anims: &[BubbleAnim]) {
        let was_visible = self.visible;
        self.anims = self
            .bubbles
            .iter()
            .enumerate()
            .map(|(idx, bubble)| {
                if let Some(old_pos) = prev_bubbles.iter().position(|b| b.id == bubble.id) {
                    if let Some(old) = prev_anims.get(old_pos) {
                        return *old;
                    }
                }
                BubbleAnim {
                    y: Self::target_slot_y(idx),
                    // 隐藏占位的气泡正在等回答窗飞入落位，直接置 1.0 避免交接瞬间再次滑入。
                    enter: if bubble.hidden || !was_visible || prev_bubbles.is_empty() {
                        1.0
                    } else {
                        0.0
                    },
                    hover: 0.0,
                }
            })
            .collect();
    }
}

impl<T: TextEngine> OverlayModel<T> for AssistantDock<T::Layout>
where
    T::Layout: Clone,
{
    type Command = DockCommand;
    type Action = DockAction;
    type Pointer = UiPointer<DockAction>;

    fn apply(&mut self, command: DockCommand, cx: &Cx<'_, T>) -> Ops<DockAction> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        match command {
            DockCommand::Sync { bubbles, work } => {
                self.work = work;
                let prev_bubbles = std::mem::take(&mut self.bubbles);
                let prev_anims = std::mem::take(&mut self.anims);
                self.bubbles = bubbles.into_iter().take(MAX_BUBBLES).collect();
                if self.bubbles.is_empty() {
                    self.hover = None;
                    self.pressed = None;
                    self.add_hide_hold = 0.0;
                    // 保留旧气泡在退场动画期间绘制，动画结束后由 on_frame 隐藏并清空。
                    if self.visible && !prev_bubbles.is_empty() && self.transition.hide() {
                        self.bubbles = prev_bubbles;
                        self.anims = prev_anims;
                        return vec![WindowOp::SetInteractive(false), WindowOp::Redraw];
                    }
                    self.visible = false;
                    return vec![WindowOp::Hide];
                }
                let revealed_handoff = self.bubbles.iter().any(|b| {
                    !b.hidden
                        && prev_bubbles
                            .iter()
                            .any(|old| old.id == b.id && old.hidden)
                });
                self.sync_anims(&prev_bubbles, &prev_anims);
                self.visible = true;
                self.transition.show();
                if revealed_handoff {
                    // 刚由回答窗飞入落位交接显形：直接置位无入场滑入，保证 0 像素衔接。
                    self.transition.advance(1.0);
                }
                let base = self.base_bounds();
                vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                    WindowOp::Action(DockAction::BoundsChanged(base)),
                ]
            }
            DockCommand::Hide => {
                self.hover = None;
                self.pressed = None;
                self.add_hide_hold = 0.0;
                if self.visible && self.transition.hide() {
                    vec![WindowOp::SetInteractive(false), WindowOp::Redraw]
                } else {
                    self.bubbles.clear();
                    self.anims.clear();
                    self.visible = false;
                    vec![WindowOp::Hide]
                }
            }
            DockCommand::HideImmediate => {
                self.hover = None;
                self.pressed = None;
                self.add_hide_hold = 0.0;
                self.bubbles.clear();
                self.anims.clear();
                self.visible = false;
                self.transition = Transition::new(false);
                vec![WindowOp::SetInteractive(false), WindowOp::Hide]
            }
        }
    }

    fn input(&mut self, input: UiInput, _: &Cx<'_, T>) -> Ops<DockAction> {
        let mut ops = Vec::new();
        match input {
            UiInput::Hover(id) => {
                self.hover = id;
                if id.is_some() {
                    self.add_hide_hold = 0.28;
                }
                ops.push(WindowOp::Redraw);
            }
            UiInput::Press(id) => {
                self.pressed = id;
                ops.push(WindowOp::Redraw);
            }
            UiInput::Click(id) => {
                if id == ID_NEW {
                    ops.push(WindowOp::Action(DockAction::NewSession));
                } else if (ID_CLOSE_BASE..ID_CLOSE_BASE + MAX_BUBBLES as u16).contains(&id) {
                    let index = (id - ID_CLOSE_BASE) as usize;
                    if let Some(bubble) = self.bubbles.get(index) {
                        ops.push(WindowOp::Action(DockAction::CloseSession(bubble.id.clone())));
                    }
                } else if (ID_PILL_BASE..ID_PILL_BASE + MAX_BUBBLES as u16).contains(&id) {
                    let index = (id - ID_PILL_BASE) as usize;
                    if let Some(bubble) = self.bubbles.get(index) {
                        ops.push(WindowOp::Action(DockAction::ToggleSession(
                            bubble.id.clone(),
                        )));
                    }
                }
                ops.push(WindowOp::Redraw);
            }
            _ => {}
        }
        ops
    }

    fn window_event(&mut self, event: WindowEvent, _: &Cx<'_, T>) -> Ops<DockAction> {
        match event {
            WindowEvent::SystemDragEnded { bounds } => {
                self.custom_pos = Some((bounds.x, bounds.y));
                let clamped = self.base_bounds();
                self.custom_pos = Some((clamped.x, clamped.y));
                vec![
                    WindowOp::SetBounds(clamped),
                    WindowOp::Redraw,
                    WindowOp::Action(DockAction::BoundsChanged(clamped)),
                ]
            }
            WindowEvent::DpiChanged { dpi, .. } if dpi != 0 && dpi != self.dpi => {
                self.dpi = dpi;
                let clamped = self.base_bounds();
                vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::Redraw,
                    WindowOp::Action(DockAction::BoundsChanged(clamped)),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn set_look(&mut self, look: &Look) -> Ops<DockAction> {
        self.look = *look;
        vec![WindowOp::Redraw]
    }

    fn on_frame(&mut self, dt: f32, cx: &Cx<'_, T>) -> Ops<DockAction> {
        let (_, finished) = self.transition.tick(cx.now);
        let hovered_idx = self.hovered_pill_index();
        let add_target = if self.hover == Some(ID_NEW) { 1.0 } else { 0.0 };
        let (next_add, _) = approach(self.add_hover, add_target, dt, 18.0, 0.01);
        self.add_hover = next_add;
        if self.hover.is_some() {
            self.add_hide_hold = 0.28;
        } else if self.add_hide_hold > 0.0 {
            self.add_hide_hold = (self.add_hide_hold - dt).max(0.0);
        }
        let reveal_target = if self.hover.is_some() || self.add_hide_hold > 0.0 {
            1.0
        } else {
            0.0
        };
        let (next_reveal, _) = approach(self.add_reveal, reveal_target, dt, 18.0, 0.01);
        self.add_reveal = next_reveal;
        for (idx, anim) in self.anims.iter_mut().enumerate() {
            let target_y = Self::target_slot_y(idx);
            let target_hover = if hovered_idx == Some(idx) { 1.0 } else { 0.0 };
            let (ny, _) = approach(anim.y, target_y, dt, 18.0, 0.25);
            let (ne, _) = approach(anim.enter, 1.0, dt, 14.0, 0.01);
            let (nh, _) = approach(anim.hover, target_hover, dt, 20.0, 0.01);
            anim.y = ny;
            anim.enter = ne;
            anim.hover = nh;
        }
        let mut ops = Vec::new();
        if finished && self.transition.is_fully_hidden() {
            self.visible = false;
            self.bubbles.clear();
            self.anims.clear();
            ops.push(WindowOp::Hide);
            return ops;
        }
        ops.push(WindowOp::Redraw);
        ops
    }

    fn wants_frames(&self, _: Instant) -> bool {
        self.transition.is_animating()
            || (self.visible && (self.has_running() || self.has_unread_done() || !self.anims_settled()))
    }

    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        self.visible.then(|| FrameSpec {
            bounds: self.animated_bounds(),
            dpi: self.dpi,
            alpha: self.transition.visual(),
        })
    }

    fn draw<C: Canvas<Text = T>>(&self, canvas: &mut C, now: Instant) {
        let light = self.look.theme.tone == Tone::Light;
        let [ar, ag, ab] = self.look.theme.accent;
        let accent = Color::new(f32::from(ar) / 255.0, f32::from(ag) / 255.0, f32::from(ab) / 255.0, 1.0);
        let accent_soft = if light {
            accent
        } else {
            Color::new(96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0, 1.0)
        };
        let pill_bg = if light {
            Color::new(1.0, 1.0, 1.0, 0.96)
        } else {
            Color::new(28.0 / 255.0, 29.0 / 255.0, 34.0 / 255.0, 0.94)
        };
        let pill_hover_bg = if light {
            Color::new(1.0, 1.0, 1.0, 0.99)
        } else {
            Color::new(38.0 / 255.0, 40.0 / 255.0, 48.0 / 255.0, 0.97)
        };
        let border = if light {
            Color::new(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.11)
        } else {
            Color::new(1.0, 1.0, 1.0, 0.13)
        };
        let fg = if light {
            Color::new(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.92)
        } else {
            Color::new(241.0 / 255.0, 245.0 / 255.0, 249.0 / 255.0, 0.93)
        };
        let subtle = if light {
            Color::new(100.0 / 255.0, 116.0 / 255.0, 139.0 / 255.0, 0.85)
        } else {
            Color::new(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.85)
        };
        let green = Color::new(34.0 / 255.0, 197.0 / 255.0, 94.0 / 255.0, 1.0);
        let red = Color::new(248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0, 1.0);

        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();

        for (index, bubble) in self.bubbles.iter().enumerate() {
            if bubble.hidden {
                continue;
            }
            let rect = self.pill_rect(index);
            let anim = self.anims.get(index).copied().unwrap_or(BubbleAnim {
                y: rect.top,
                enter: 1.0,
                hover: 0.0,
            });
            let alpha = ease_out_cubic(anim.enter.clamp(0.0, 1.0));
            let hover = anim.hover;

            // 多层高斯衰减柔和悬浮阴影，告别生硬双层黑边。
            paint::soft_rounded_shadow(canvas, rect, PILL_RADIUS, light, alpha, hover);

            let bg = Color::new(
                pill_bg.r + (pill_hover_bg.r - pill_bg.r) * hover,
                pill_bg.g + (pill_hover_bg.g - pill_bg.g) * hover,
                pill_bg.b + (pill_hover_bg.b - pill_bg.b) * hover,
                (pill_bg.a + (pill_hover_bg.a - pill_bg.a) * hover) * alpha,
            );
            canvas.fill_rounded_rect(rect, PILL_RADIUS, bg);

            let stroke_color = if hover > 0.05 {
                Color::new(
                    border.r + (accent_soft.r - border.r) * hover * 0.45,
                    border.g + (accent_soft.g - border.g) * hover * 0.45,
                    border.b + (accent_soft.b - border.b) * hover * 0.45,
                    (border.a + 0.14 * hover) * alpha,
                )
            } else {
                Color::new(border.r, border.g, border.b, border.a * alpha)
            };
            canvas.stroke_rounded_rect(
                Rect::new(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5),
                PILL_RADIUS - 0.5,
                stroke_color,
                Stroke::plain(1.0),
            );

            // 左侧状态指示：运行中为流体三点波浪律动，未读完成为呼吸绿点，已读为柔和灰点，出错为红点。
            let indicator = Point::new(rect.left + 17.5, (rect.top + rect.bottom) * 0.5);
            match bubble.status {
                DockStatus::Running => {
                    paint::fluid_dots(
                        canvas,
                        Point::new(rect.left + 21.0, indicator.y),
                        2.1,
                        2.6,
                        Color::new(accent_soft.r, accent_soft.g, accent_soft.b, alpha),
                        elapsed,
                    );
                }
                DockStatus::Done if bubble.unread => {
                    let pulse = 0.5 + 0.5 * (elapsed * 2.6).sin();
                    canvas.fill_circle(
                        indicator,
                        5.2 + pulse * 1.4,
                        Color::new(green.r, green.g, green.b, (0.14 + 0.10 * (1.0 - pulse)) * alpha),
                    );
                    canvas.fill_circle(indicator, 3.5, Color::new(green.r, green.g, green.b, alpha));
                }
                DockStatus::Done => {
                    canvas.fill_circle(
                        indicator,
                        3.0,
                        Color::new(subtle.r, subtle.g, subtle.b, 0.55 * alpha),
                    );
                }
                DockStatus::Error => {
                    canvas.fill_circle(indicator, 3.5, Color::new(red.r, red.g, red.b, alpha));
                }
                DockStatus::Idle => {
                    canvas.stroke_circle(
                        indicator,
                        3.5,
                        Color::new(subtle.r, subtle.g, subtle.b, 0.65 * alpha),
                        Stroke::plain(1.3),
                    );
                }
            }

            // 单行标题 / 当前步骤：右侧留足内边距并在悬停时稳定避让关闭按钮，由 paint::label 自动省略号截断并裁剪。
            let label = if bubble.status == DockStatus::Running && !bubble.step.trim().is_empty() {
                bubble.step.as_str()
            } else if !bubble.title.trim().is_empty() {
                bubble.title.as_str()
            } else {
                "新对话"
            };
            let text_left = if bubble.status == DockStatus::Running {
                rect.left + 36.0
            } else {
                rect.left + 32.0
            };
            let right_limit = rect.right - (16.0 + 20.0 * hover);
            paint::label(
                canvas,
                label,
                &paint::label_style(12.5, if bubble.unread { 600 } else { 400 }),
                Rect::new(text_left, rect.top, right_limit, rect.bottom),
                Color::new(fg.r, fg.g, fg.b, fg.a * alpha),
            );

            // 悬停时右侧同心淡入轻量关闭 × 按钮。
            if hover > 0.05 {
                let close = self.close_rect(index);
                let close_id = ID_CLOSE_BASE + index as u16;
                if self.hover == Some(close_id) {
                    canvas.fill_rounded_rect(
                        close,
                        close.width() * 0.5,
                        Color::new(fg.r, fg.g, fg.b, (if light { 0.09 } else { 0.16 }) * hover * alpha),
                    );
                }
                let cx = (close.left + close.right) * 0.5;
                let cy = (close.top + close.bottom) * 0.5;
                let icon_size = 11.0;
                let icon_col = if self.hover == Some(close_id) { fg } else { subtle };
                canvas.save();
                canvas.concat_transform(Transform {
                    scale: icon_size / 24.0,
                    dx: cx - icon_size * 0.5,
                    dy: cy - icon_size * 0.5,
                });
                canvas.stroke_icon(
                    &CLOSE_ICON,
                    Color::new(icon_col.r, icon_col.g, icon_col.b, icon_col.a * hover * alpha),
                    Stroke::round(2.1),
                );
                canvas.restore();
            }
        }

        // 底部圆形纯图标 `+` 按钮：平时收起不可见，仅鼠标移到停靠栏上且存在可见气泡时柔和滑出淡入。
        let has_visible_bubble = self.bubbles.iter().any(|b| !b.hidden);
        let add_alpha = ease_out_cubic(self.add_reveal.clamp(0.0, 1.0));
        if has_visible_bubble && add_alpha > 0.02 {
            let add = self.add_rect();
            let slide_y = -(1.0 - add_alpha) * 7.0;
            let add_center = Point::new(
                (add.left + add.right) * 0.5,
                (add.top + add.bottom) * 0.5 + slide_y,
            );
            let ah = self.add_hover;
            paint::soft_circle_shadow(canvas, add_center, ADD_SIZE * 0.5, light, add_alpha, ah);
            let bg = Color::new(
                pill_bg.r + (pill_hover_bg.r - pill_bg.r) * ah,
                pill_bg.g + (pill_hover_bg.g - pill_bg.g) * ah,
                pill_bg.b + (pill_hover_bg.b - pill_bg.b) * ah,
                (pill_bg.a + (pill_hover_bg.a - pill_bg.a) * ah) * add_alpha,
            );
            canvas.fill_circle(add_center, ADD_SIZE * 0.5, bg);
            let stroke_col = if ah > 0.05 {
                Color::new(
                    accent_soft.r,
                    accent_soft.g,
                    accent_soft.b,
                    (0.2 + 0.3 * ah) * add_alpha,
                )
            } else {
                Color::new(border.r, border.g, border.b, border.a * add_alpha)
            };
            canvas.stroke_circle(add_center, ADD_SIZE * 0.5 - 0.5, stroke_col, Stroke::plain(1.0));
            canvas.save();
            canvas.concat_transform(Transform {
                scale: 15.0 / 24.0,
                dx: add_center.x - 7.5,
                dy: add_center.y - 7.5,
            });
            let icon_col = if ah > 0.5 { fg } else { subtle };
            canvas.stroke_icon(
                &PLUS_ICON,
                Color::new(icon_col.r, icon_col.g, icon_col.b, icon_col.a * add_alpha),
                Stroke::round(2.0),
            );
            canvas.restore();
        }
    }

    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        if !self.visible || self.bubbles.is_empty() {
            return map;
        }
        for (index, bubble) in self.bubbles.iter().take(MAX_BUBBLES).enumerate() {
            if bubble.hidden {
                continue;
            }
            map.push(
                ID_PILL_BASE + index as u16,
                self.pill_rect(index),
                HitKind::DraggableButton,
            );
            map.push(
                ID_CLOSE_BASE + index as u16,
                self.close_rect(index),
                HitKind::Button,
            );
        }
        if self.add_reveal > 0.05 || self.hover.is_some() {
            map.push(ID_NEW, self.add_rect(), HitKind::DraggableButton);
        }
        map.set_hover(self.hover);
        map
    }

    fn glass(&self) -> Vec<Shape> {
        if self.look.profile != Profile::Css || self.look.glass.is_none() || !self.visible || self.bubbles.is_empty() {
            return Vec::new();
        }
        let mut shapes: Vec<Shape> = self
            .bubbles
            .iter()
            .take(MAX_BUBBLES)
            .enumerate()
            .filter(|(_, b)| !b.hidden)
            .map(|(index, _)| Shape::RoundedRect {
                rect: self.pill_rect(index),
                radius: PILL_RADIUS,
            })
            .collect();
        if self.add_reveal > 0.05 {
            shapes.push(Shape::RoundedRect {
                rect: self.add_rect(),
                radius: ADD_SIZE * 0.5,
            });
        }
        shapes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeLayout, FakeText};
    use std::rc::Rc;

    const WORK: PxRect = PxRect::new(0, 0, 1920, 1040);

    fn cx(text: &FakeText) -> Cx<'_, FakeText> {
        Cx {
            now: Instant::now(),
            dpi: 96,
            area: PxRect::default(),
            text,
        }
    }

    fn bubble(id: &str, status: DockStatus) -> DockBubble {
        DockBubble {
            id: id.into(),
            title: format!("问题 {id}"),
            step: "深度思考中…".into(),
            status,
            unread: status == DockStatus::Done,
            expanded: false,
            hidden: false,
        }
    }

    #[test]
    fn pins_to_right_edge_and_animates_only_while_needed() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let ops = dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("a", DockStatus::Running), bubble("b", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let reported = ops
            .iter()
            .find_map(|op| match op {
                WindowOp::Action(DockAction::BoundsChanged(b)) => Some(*b),
                _ => None,
            })
            .unwrap();
        assert_eq!(reported.x + reported.width, 1920 - EDGE as i32);
        assert!(OverlayModel::<FakeText>::wants_frames(&dock, Instant::now()));

        dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("b", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        assert!(dock.visible);
    }

    #[test]
    fn drag_preserves_custom_position_clamped_to_work_area() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        // 拖到左侧位置后，再次 Sync 仍保留拖动位置。
        let ops = dock.window_event(
            WindowEvent::SystemDragEnded {
                bounds: PxRect::new(60, 180, 216, 100),
            },
            &cx(&FakeText),
        );
        assert!(ops.iter().any(|op| matches!(op, WindowOp::Action(DockAction::BoundsChanged(r)) if r.x == 60 && r.y == 180)));
        assert!(dock.anchored_left());

        let sync_ops = dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let moved_rect = sync_ops
            .iter()
            .find_map(|op| match op {
                WindowOp::Action(DockAction::BoundsChanged(r)) => Some(*r),
                _ => None,
            })
            .unwrap();
        assert_eq!((moved_rect.x, moved_rect.y), (60, 180));
    }

    #[test]
    fn dispatches_toggle_close_and_new_session_actions() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let map = OverlayModel::<FakeText>::hit(&dock);
        assert_eq!(map.at((40, 24)).map(|r| r.kind), Some(HitKind::DraggableButton));
        // 未悬停时 `+` 按钮隐藏且不参与命中；悬停后渐显并可点击。
        let add = dock.add_rect();
        let add_pt = (((add.left + add.right) * 0.5) as i32, ((add.top + add.bottom) * 0.5) as i32);
        assert_eq!(map.at(add_pt), None);
        dock.input(UiInput::Hover(Some(ID_PILL_BASE)), &cx(&FakeText));
        let hovered_map = OverlayModel::<FakeText>::hit(&dock);
        assert_eq!(hovered_map.at(add_pt).map(|r| r.id), Some(ID_NEW));
        let toggle = dock.input(UiInput::Click(ID_PILL_BASE), &cx(&FakeText));
        assert!(toggle.contains(&WindowOp::Action(DockAction::ToggleSession("s1".into()))));
        let close = dock.input(UiInput::Click(ID_CLOSE_BASE), &cx(&FakeText));
        assert!(close.contains(&WindowOp::Action(DockAction::CloseSession("s1".into()))));
        let new_op = dock.input(UiInput::Click(ID_NEW), &cx(&FakeText));
        assert!(new_op.contains(&WindowOp::Action(DockAction::NewSession)));
    }
}
