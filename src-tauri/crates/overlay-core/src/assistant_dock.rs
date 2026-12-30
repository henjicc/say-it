//! 智能助手多气泡挂起停靠栏：贴屏幕边缘纵向堆叠的轻盈单行胶囊，外加底部圆形 `+` 按钮。
//!
//! 仅在存在「已挂起」会话时显示；支持按住任意气泡或 `+` 按钮自由拖动位置，短按展开或新建；
//! 入场/退场带贴边滑入滑出动效，新增/移除气泡平滑重排，悬停轻微内移并淡入关闭按钮。

use crate::anim::{approach, ease_in_out_cubic, ease_out_cubic, Transition};
use crate::canvas::{Canvas, SvgIcon, TextEngine};
use crate::geom::{Color, Point, PxRect, Rect, Shape, Stroke, Transform};
use crate::look::{Look, Tone};
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::*;
use std::time::{Duration, Instant};

pub const PILL_WIDTH: f32 = 180.0;
const PILL_HEIGHT: f32 = 38.0;
const PILL_RADIUS: f32 = 19.0;
const PILL_GAP: f32 = 8.0;
const ADD_SIZE: f32 = 34.0;
/// 四周透明留白（DIP）：为柔和扩散阴影（约 12 DIP）与悬停微移留足余量，绝不裁切阴影外缘。
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 14.0;
/// 停靠栏窗口逻辑总宽（胶囊宽 + 左右阴影留白，DIP），供外部对齐与预测共用。
pub const DOCK_DIP_WIDTH: f32 = PILL_WIDTH + PAD_X * 2.0;
const EDGE: f32 = 14.0;
const ENTER_SLIDE_DIP: f32 = 24.0;
/// 距工作区最近边缘不超过此阈值（DIP）时松手立即吸附；更靠内区域先短暂驻留再从容吸附。
const IMMEDIATE_SNAP_EDGE_DIP: f32 = 56.0;
const MID_SNAP_EDGE_DIP: f32 = 140.0;
const NEAR_MID_SNAP_DELAY_SECS: f32 = 0.65;
const CENTER_SNAP_DELAY_SECS: f32 = 1.15;
const SNAP_ANIM_MIN_SECS: f32 = 0.28;
const SNAP_ANIM_MAX_SECS: f32 = 0.42;
pub const MAX_BUBBLES: usize = 5;

/// 停靠栏贴边吸附方向（屏幕上下左右四边就近吸附）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockEdge {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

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

/// 将拖放后的停靠栏矩形吸附到工作区四边（左 / 右 / 上 / 下）中距离最近的一侧。
pub fn snap_dock_to_nearest_edge(
    dropped: PxRect,
    work: PxRect,
    scale: f64,
) -> (PxRect, DockEdge) {
    if work.width <= 0 || work.height <= 0 {
        return (dropped, DockEdge::Right);
    }
    let edge = (f64::from(EDGE) * scale.max(1.0)).round() as i32;
    let min_x = work.x + edge;
    let max_x = (work.right() - dropped.width - edge).max(min_x);
    let min_y = work.y + edge;
    let max_y = (work.bottom() - dropped.height - edge).max(min_y);

    let d_left = dropped.x - min_x;
    let d_right = max_x - dropped.x;
    let d_top = dropped.y - min_y;
    let d_bottom = max_y - dropped.y;

    let (snap_x, snap_y, dock_edge) = if d_left <= d_right && d_left <= d_top && d_left <= d_bottom
    {
        (min_x, dropped.y.clamp(min_y, max_y), DockEdge::Left)
    } else if d_right <= d_top && d_right <= d_bottom {
        (max_x, dropped.y.clamp(min_y, max_y), DockEdge::Right)
    } else if d_top <= d_bottom {
        (dropped.x.clamp(min_x, max_x), min_y, DockEdge::Top)
    } else {
        (dropped.x.clamp(min_x, max_x), max_y, DockEdge::Bottom)
    };
    (
        PxRect::new(snap_x, snap_y, dropped.width, dropped.height),
        dock_edge,
    )
}

/// 按松手点到工作区四边的内侧余量计算驻留延迟与滑行时长：
/// 紧贴边缘或拖出工作区外侧时立即平滑回弹贴边，落在屏幕内侧中间区域时先原位停留片刻再从容滑入。
fn snap_delay_and_duration(from: PxRect, to: PxRect, work: PxRect, scale: f64) -> (Duration, f32) {
    let s = scale.max(1.0) as f32;
    let dist_dip = ((to.x - from.x) as f32).hypot((to.y - from.y) as f32) / s;
    let inward_dip = if work.width > 0 && work.height > 0 {
        let edge = (f64::from(EDGE) * scale.max(1.0)).round() as i32;
        let min_x = work.x + edge;
        let max_x = (work.right() - from.width - edge).max(min_x);
        let min_y = work.y + edge;
        let max_y = (work.bottom() - from.height - edge).max(min_y);
        let clearance = (from.x - min_x)
            .min(max_x - from.x)
            .min(from.y - min_y)
            .min(max_y - from.y);
        (clearance.max(0) as f32) / s
    } else {
        dist_dip
    };
    let delay_secs = if inward_dip <= IMMEDIATE_SNAP_EDGE_DIP {
        0.0
    } else if inward_dip <= MID_SNAP_EDGE_DIP {
        NEAR_MID_SNAP_DELAY_SECS
    } else {
        CENTER_SNAP_DELAY_SECS
    };
    let duration = (SNAP_ANIM_MIN_SECS
        + (dist_dip / 1200.0) * (SNAP_ANIM_MAX_SECS - SNAP_ANIM_MIN_SECS))
        .clamp(SNAP_ANIM_MIN_SECS, SNAP_ANIM_MAX_SECS);
    (Duration::from_secs_f32(delay_secs), duration)
}

/// 停靠栏窗口屏幕矩形的唯一权威算法（与 `AssistantDock::base_bounds` 完全一致）：
/// 始终按 `dock_edge` 贴合工作区四边之一，并在气泡增删变化尺寸时自动保持贴边。
pub fn compute_dock_bounds(
    custom_pos: Option<(i32, i32)>,
    dock_edge: DockEdge,
    work: PxRect,
    bubble_count: usize,
    scale: f64,
) -> PxRect {
    let s = scale.max(1.0);
    let n = bubble_count.clamp(1, MAX_BUBBLES);
    let dip_w = PILL_WIDTH + PAD_X * 2.0;
    let pills_h = n as f32 * PILL_HEIGHT + (n.saturating_sub(1)) as f32 * PILL_GAP;
    let dip_h = PAD_Y * 2.0 + pills_h + PILL_GAP + ADD_SIZE;
    let width = (f64::from(dip_w) * s).round() as i32;
    let height = (f64::from(dip_h) * s).round() as i32;
    let edge = (f64::from(EDGE) * s).round() as i32;
    if work.width > 0 && work.height > 0 {
        let min_x = work.x + edge;
        let max_x = (work.right() - width - edge).max(min_x);
        let min_y = work.y + edge;
        let max_y = (work.bottom() - height - edge).max(min_y);
        if let Some((cx, cy)) = custom_pos {
            let (x, y) = match dock_edge {
                DockEdge::Left => (min_x, cy.clamp(min_y, max_y)),
                DockEdge::Right => (max_x, cy.clamp(min_y, max_y)),
                DockEdge::Top => (cx.clamp(min_x, max_x), min_y),
                DockEdge::Bottom => (cx.clamp(min_x, max_x), max_y),
            };
            return PxRect::new(x, y, width, height);
        }
        let preferred_y = work.y + ((work.height - height) as f32 * 0.42).round() as i32;
        PxRect::new(max_x, preferred_y.clamp(min_y, max_y), width, height)
    } else if let Some((cx, cy)) = custom_pos {
        PxRect::new(cx, cy, width, height)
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

/// 预测停靠栏在拥有 `bubble_count` 条气泡时，第 `slot` 条胶囊的精确屏幕矩形（自动遵循用户真实拖动位置与吸附边）。
pub fn predict_dock_pill_screen_rect(
    custom_pos: Option<(i32, i32)>,
    dock_edge: DockEdge,
    work: PxRect,
    bubble_count: usize,
    slot: usize,
    scale: f64,
) -> PxRect {
    dock_pill_screen_rect(
        compute_dock_bounds(custom_pos, dock_edge, work, bubble_count, scale),
        slot,
        scale,
    )
}

#[derive(Clone, Debug, PartialEq)]
pub enum DockCommand {
    Sync {
        bubbles: Vec<DockBubble>,
        work: PxRect,
    },
    /// 在首次挂起或空栏重显前同步停靠锚点与吸附边，保证与回答窗折叠落点 1:1 对齐。
    SetAnchor {
        custom_pos: (i32, i32),
        edge: DockEdge,
        work: PxRect,
    },
    /// 临时隐藏或恢复底部 `+` 按钮（点 `+` 原地变身为语音悬浮球期间隐藏占位）。
    SetAddHidden(bool),
    Hide,
    /// 立即隐藏停靠栏（无渐隐残留），用于最后一条气泡点击展开为回答窗时的无缝交接。
    HideImmediate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockAction {
    ToggleSession(String),
    CloseSession(String),
    /// 点击底部 `+` 按钮：附带该按钮此刻的精确屏幕矩形与停靠侧，供原位变身为语音悬浮球。
    NewSession {
        add_rect: PxRect,
        anchored_left: bool,
    },
    /// 停靠栏实际屏幕矩形、用户自定义拖动坐标、吸附边与所在屏工作区（DesktopPx），供挂起飞入与展开对齐使用。
    BoundsChanged {
        bounds: PxRect,
        custom_pos: Option<(i32, i32)>,
        edge: DockEdge,
        work: PxRect,
    },
}

#[derive(Clone, Copy, Debug)]
struct SnapAnim {
    from: PxRect,
    to: PxRect,
    /// 开始向边缘滑行的时刻；未到达前静停在 `from`，由 `next_wakeup` 一次性唤醒。
    start_at: Instant,
    duration_secs: f32,
    progress: f32,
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
    /// 点击 `+` 变身为悬浮球期间暂时隐藏 `+` 按钮，避免与原位悬浮球重叠。
    add_hidden: bool,
    work: PxRect,
    /// 用户手动拖动后的停靠位置（DesktopPx）；未拖动时贴右侧工作区边缘。
    custom_pos: Option<(i32, i32)>,
    /// 当前就近吸附的工作区边缘（上/下/左/右）。
    dock_edge: DockEdge,
    /// 松手后的平滑贴边吸附动画。
    snap_anim: Option<SnapAnim>,
    hover: Option<u16>,
    pressed: Option<u16>,
    epoch: Instant,
    /// 各气泡标题/步骤的缓存排版与内容宽度，在 `Sync` 时重建，避免 60fps 逐帧重新排版。
    label_layouts: Vec<Option<(L, f32)>>,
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
            add_hidden: false,
            work: PxRect::default(),
            custom_pos: None,
            dock_edge: DockEdge::Right,
            snap_anim: None,
            hover: None,
            pressed: None,
            epoch: Instant::now(),
            label_layouts: Vec::new(),
        }
    }

    fn bubble_label<'a>(&self, bubble: &'a DockBubble) -> &'a str {
        if !bubble.title.trim().is_empty() {
            bubble.title.as_str()
        } else if bubble.status == DockStatus::Running && !bubble.step.trim().is_empty() {
            bubble.step.as_str()
        } else {
            self.look.locale.tr("新对话", "新對話", "New Chat")
        }
    }

    fn bubble_font_weight(bubble: &DockBubble) -> u16 {
        if bubble.status == DockStatus::Done && bubble.unread {
            600
        } else {
            400
        }
    }

    fn rebuild_label_layouts<T: TextEngine<Layout = L>>(&mut self, text: &T) {
        self.label_layouts = self
            .bubbles
            .iter()
            .map(|bubble| {
                let label = self.bubble_label(bubble);
                let style = paint::label_style(12.5, Self::bubble_font_weight(bubble));
                text.layout(label, &style, 10000.0, PILL_HEIGHT).map(|layout| {
                    let width = text.metrics(&layout).width;
                    (layout, width)
                })
            })
            .collect();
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

    /// 停靠栏是否偏向屏幕左半侧（决定 `+` 按钮对齐侧与展开方向）。
    fn anchored_left(&self) -> bool {
        match self.dock_edge {
            DockEdge::Left => return true,
            DockEdge::Right => return false,
            DockEdge::Top | DockEdge::Bottom => {}
        }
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
        if self.bubbles.is_empty() {
            let scale = self.scale();
            let width = (self.dip_width() * scale).round() as i32;
            let height = (self.dip_height() * scale).round() as i32;
            return PxRect::new(0, 0, width, height);
        }
        compute_dock_bounds(
            self.custom_pos,
            self.dock_edge,
            self.work,
            self.bubbles.len(),
            f64::from(self.scale()),
        )
    }

    /// 当前实时停靠栏矩形（含松手驻留与吸附滑行插值，不含入/退场淡入位移）。
    fn current_bounds(&self) -> PxRect {
        if let Some(snap) = self.snap_anim {
            let t = ease_in_out_cubic(snap.progress.clamp(0.0, 1.0));
            let lerp = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
            PxRect::new(
                lerp(snap.from.x, snap.to.x),
                lerp(snap.from.y, snap.to.y),
                snap.to.width,
                snap.to.height,
            )
        } else {
            self.base_bounds()
        }
    }

    fn animated_bounds(&self) -> PxRect {
        let mut rect = self.current_bounds();
        let visual = self.transition.visual();
        if visual < 0.999 {
            let slide = ((1.0 - visual) * ENTER_SLIDE_DIP * self.scale()).round() as i32;
            match self.dock_edge {
                DockEdge::Left => rect.x -= slide,
                DockEdge::Right => rect.x += slide,
                DockEdge::Top => rect.y -= slide,
                DockEdge::Bottom => rect.y += slide,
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
        // 悬停保持稳固零位移，仅以柔和描边、阴影微抬与羽化关闭按钮反馈。
        let left = PAD_X + enter_dx;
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
                    self.label_layouts.clear();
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
                self.rebuild_label_layouts(cx.text);
                self.visible = true;
                self.transition.show();
                if revealed_handoff {
                    // 刚由回答窗飞入落位交接显形：直接置位无入场滑入，保证 0 像素衔接。
                    self.transition.advance(1.0);
                }
                let base = self.base_bounds();
                if let Some(snap) = &mut self.snap_anim {
                    snap.from.width = base.width;
                    snap.from.height = base.height;
                    snap.to = base;
                }
                let current_bounds = self.current_bounds();
                vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                    WindowOp::Action(DockAction::BoundsChanged {
                        bounds: current_bounds,
                        custom_pos: self.custom_pos,
                        edge: self.dock_edge,
                        work: self.work,
                    }),
                ]
            }
            DockCommand::SetAnchor {
                custom_pos,
                edge,
                work,
            } => {
                self.custom_pos = Some(custom_pos);
                self.dock_edge = edge;
                if work.width > 0 && work.height > 0 {
                    self.work = work;
                }
                self.snap_anim = None;
                if self.visible && !self.bubbles.is_empty() {
                    let current = self.current_bounds();
                    vec![
                        WindowOp::SetBounds(self.animated_bounds()),
                        WindowOp::Redraw,
                        WindowOp::Action(DockAction::BoundsChanged {
                            bounds: current,
                            custom_pos: self.custom_pos,
                            edge: self.dock_edge,
                            work: self.work,
                        }),
                    ]
                } else {
                    Vec::new()
                }
            }
            DockCommand::SetAddHidden(hidden) => {
                self.add_hidden = hidden;
                if hidden && self.hover == Some(ID_NEW) {
                    self.hover = None;
                }
                if self.visible {
                    vec![WindowOp::Redraw]
                } else {
                    Vec::new()
                }
            }
            DockCommand::Hide => {
                self.hover = None;
                self.pressed = None;
                self.add_hide_hold = 0.0;
                if self.visible && self.transition.hide() {
                    vec![WindowOp::SetInteractive(false), WindowOp::Redraw]
                } else {
                    self.snap_anim = None;
                    self.bubbles.clear();
                    self.anims.clear();
                    self.label_layouts.clear();
                    self.visible = false;
                    vec![WindowOp::Hide]
                }
            }
            DockCommand::HideImmediate => {
                self.hover = None;
                self.pressed = None;
                self.add_hide_hold = 0.0;
                self.snap_anim = None;
                self.bubbles.clear();
                self.anims.clear();
                self.label_layouts.clear();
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
                    let base = self.current_bounds();
                    let add = self.add_rect();
                    let s = self.scale();
                    let add_rect = PxRect::new(
                        base.x + (add.left * s).round() as i32,
                        base.y + (add.top * s).round() as i32,
                        (add.width() * s).round() as i32,
                        (add.height() * s).round() as i32,
                    );
                    ops.push(WindowOp::Action(DockAction::NewSession {
                        add_rect,
                        anchored_left: self.anchored_left(),
                    }));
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

    fn window_event(&mut self, event: WindowEvent, cx: &Cx<'_, T>) -> Ops<DockAction> {
        match event {
            WindowEvent::SystemDragEnded { bounds } => {
                if !self.visible || self.bubbles.is_empty() {
                    return Vec::new();
                }
                if cx.dpi != 0 {
                    self.dpi = cx.dpi;
                }
                if cx.area.width > 0 && cx.area.height > 0 {
                    self.work = cx.area;
                }
                let (snapped, edge) =
                    snap_dock_to_nearest_edge(bounds, self.work, f64::from(self.scale()));
                self.dock_edge = edge;
                self.custom_pos = Some((snapped.x, snapped.y));
                let target = self.base_bounds();
                self.custom_pos = Some((target.x, target.y));
                let start = PxRect::new(bounds.x, bounds.y, target.width, target.height);
                if start.x != target.x || start.y != target.y {
                    let (delay, duration_secs) =
                        snap_delay_and_duration(start, target, self.work, f64::from(self.scale()));
                    self.snap_anim = Some(SnapAnim {
                        from: start,
                        to: target,
                        start_at: cx.now + delay,
                        duration_secs,
                        progress: 0.0,
                    });
                } else {
                    self.snap_anim = None;
                }
                let current_bounds = self.current_bounds();
                vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::Redraw,
                    WindowOp::Action(DockAction::BoundsChanged {
                        bounds: current_bounds,
                        custom_pos: self.custom_pos,
                        edge: self.dock_edge,
                        work: self.work,
                    }),
                ]
            }
            WindowEvent::DpiChanged { dpi, suggested } if dpi != 0 && dpi != self.dpi => {
                self.dpi = dpi;
                let sized = self.base_bounds();
                // 混屏拖拽触发的 WM_DPICHANGED 带系统建议位置：原位按新 DPI 缩放而不回跳旧屏，
                // 最终吸附位置待 SystemDragEnded 拿到新屏工作区后统一落位并上报。
                if suggested.width > 0 && suggested.height > 0 {
                    let next = PxRect::new(suggested.x, suggested.y, sized.width, sized.height);
                    self.snap_anim = None;
                    return vec![WindowOp::SetBounds(next), WindowOp::Redraw];
                }
                if let Some(snap) = &mut self.snap_anim {
                    snap.from.width = sized.width;
                    snap.from.height = sized.height;
                    snap.to = sized;
                }
                let current_bounds = self.current_bounds();
                vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::Redraw,
                    WindowOp::Action(DockAction::BoundsChanged {
                        bounds: current_bounds,
                        custom_pos: self.custom_pos,
                        edge: self.dock_edge,
                        work: self.work,
                    }),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn set_look(&mut self, look: &Look) -> Ops<DockAction> {
        if self.look.locale != look.locale {
            self.label_layouts.clear();
        }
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
        let mut snap_moved = false;
        let mut snap_finished = false;
        if let Some(snap) = &mut self.snap_anim {
            let can_advance = cx.now >= snap.start_at && (snap.progress > 0.0 || self.pressed.is_none());
            if can_advance {
                snap.progress = (snap.progress + dt / snap.duration_secs.max(0.05)).min(1.0);
                snap_moved = true;
                if snap.progress >= 1.0 {
                    self.snap_anim = None;
                    snap_finished = true;
                }
            }
        }
        let mut ops = Vec::new();
        if finished && self.transition.is_fully_hidden() {
            self.visible = false;
            self.snap_anim = None;
            self.bubbles.clear();
            self.anims.clear();
            self.label_layouts.clear();
            ops.push(WindowOp::Hide);
            return ops;
        }
        if snap_moved {
            let current = self.current_bounds();
            ops.push(WindowOp::SetBounds(self.animated_bounds()));
            if snap_finished {
                ops.push(WindowOp::Action(DockAction::BoundsChanged {
                    bounds: current,
                    custom_pos: self.custom_pos,
                    edge: self.dock_edge,
                    work: self.work,
                }));
            }
        }
        ops.push(WindowOp::Redraw);
        ops
    }

    fn wants_frames(&self, now: Instant) -> bool {
        let snap_active = self.snap_anim.is_some_and(|snap| {
            now >= snap.start_at && (snap.progress > 0.0 || self.pressed.is_none())
        });
        self.transition.is_animating()
            || (self.visible
                && (snap_active
                    || self.has_running()
                    || self.has_unread_done()
                    || !self.anims_settled()))
    }

    fn next_wakeup(&self, now: Instant) -> Option<Instant> {
        self.visible
            .then(|| {
                self.snap_anim
                    .filter(|snap| now < snap.start_at && self.pressed.is_none())
                    .map(|snap| snap.start_at)
            })
            .flatten()
    }

    fn is_static_transition(&self) -> bool {
        self.transition.is_animating()
            && self.snap_anim.is_none()
            && !self.has_running()
            && !self.has_unread_done()
            && self.anims_settled()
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
        // 气泡默认使用实底背景（不透明），避免桌面文字透出干扰阅读。
        let pill_bg = if light {
            Color::new(1.0, 1.0, 1.0, 1.0)
        } else {
            Color::new(28.0 / 255.0, 29.0 / 255.0, 34.0 / 255.0, 1.0)
        };
        let pill_hover_bg = if light {
            Color::new(1.0, 1.0, 1.0, 1.0)
        } else {
            Color::new(36.0 / 255.0, 38.0 / 255.0, 46.0 / 255.0, 1.0)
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

            // 左侧同心状态指示（16×16 与左圆角 R=19 严格同心）：
            // 运行中为纯扁平旋转四芒星 + 闪烁微尘，未读完成为纯扁平呼吸绿点，已读为柔和灰点，出错为扁平珊瑚红菱形。
            let indicator = Point::new(
                rect.left + paint::BUBBLE_INDICATOR_X,
                (rect.top + rect.bottom) * 0.5,
            );
            match bubble.status {
                DockStatus::Running => {
                    paint::morph_spark_running(
                        canvas,
                        indicator,
                        16.0,
                        Color::new(accent_soft.r, accent_soft.g, accent_soft.b, alpha),
                        elapsed,
                    );
                }
                DockStatus::Done if bubble.unread => {
                    paint::morph_spark_done_unread(canvas, indicator, green, alpha, elapsed);
                }
                DockStatus::Done => {
                    paint::morph_spark_done_read(canvas, indicator, subtle, alpha);
                }
                DockStatus::Error => {
                    paint::morph_spark_error(canvas, indicator, red, alpha);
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

            // 单行提问标题：所有状态严格锁定左边界 0px 对齐、不画省略号，右侧由柔和羽化遮罩自然隐去，
            // 悬停时羽化区轻柔延伸覆盖右侧，直接把关闭 × 叠放在羽化区上方。
            let text_left = rect.left + paint::BUBBLE_TEXT_LEFT;
            let text_rect = Rect::new(text_left, rect.top, rect.right - 12.0, rect.bottom);
            let text_color = match bubble.status {
                DockStatus::Running => paint::loading_text_color(bg, fg, alpha, elapsed),
                DockStatus::Done if !bubble.unread => paint::mix_color(bg, fg, 0.72, alpha),
                _ => Color::new(fg.r, fg.g, fg.b, fg.a * alpha),
            };
            if let Some(Some((layout, text_w))) = self.label_layouts.get(index) {
                paint::label_feathered_layout(
                    canvas,
                    layout,
                    *text_w,
                    text_rect,
                    text_color,
                    bg,
                    28.0,
                    24.0 * hover,
                    rect.top + 7.5,
                    rect.bottom - 7.5,
                    rect.right - 7.5,
                );
            } else {
                paint::label_feathered(
                    canvas,
                    self.bubble_label(bubble),
                    &paint::label_style(12.5, Self::bubble_font_weight(bubble)),
                    text_rect,
                    text_color,
                    bg,
                    28.0,
                    24.0 * hover,
                    rect.top + 7.5,
                    rect.bottom - 7.5,
                    rect.right - 7.5,
                );
            }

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

        // 底部圆形纯图标 `+` 按钮：平时收起不可见，仅鼠标移到停靠栏上且存在可见气泡、且未变身为悬浮球时柔和滑出淡入。
        let has_visible_bubble = self.bubbles.iter().any(|b| !b.hidden);
        let add_alpha = ease_out_cubic(self.add_reveal.clamp(0.0, 1.0));
        if has_visible_bubble && !self.add_hidden && add_alpha > 0.02 {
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
        if !self.add_hidden && (self.add_reveal > 0.05 || self.hover.is_some()) {
            map.push(ID_NEW, self.add_rect(), HitKind::DraggableButton);
        }
        map.set_hover(self.hover);
        map
    }

    fn glass(&self) -> Vec<Shape> {
        // 气泡为实底不透明表面，无需窗后模糊玻璃。
        Vec::new()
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
                WindowOp::Action(DockAction::BoundsChanged { bounds, .. }) => Some(*bounds),
                _ => None,
            })
            .unwrap();
        assert_eq!(reported.x + reported.width, 1920 - EDGE as i32);
        assert!(OverlayModel::<FakeText>::wants_frames(&dock, Instant::now()));

        // 通过 SetAnchor 预设左边缘锚点后，首次显示与后续 Sync 均严格贴左而不回弹右边。
        let mut left_dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        left_dock.apply(
            DockCommand::SetAnchor {
                custom_pos: (EDGE as i32, 300),
                edge: DockEdge::Left,
                work: WORK,
            },
            &cx(&FakeText),
        );
        let left_ops = left_dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("l1", DockStatus::Running)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let left_bounds = left_ops
            .iter()
            .find_map(|op| match op {
                WindowOp::Action(DockAction::BoundsChanged { bounds, edge: DockEdge::Left, .. }) => Some(*bounds),
                _ => None,
            })
            .unwrap();
        assert_eq!((left_bounds.x, left_bounds.y), (EDGE as i32, 300));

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
    fn drag_preserves_custom_position_and_hover_keeps_pill_stationary() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        // 悬停不应产生任何水平位移。
        let before_hover = dock.pill_rect(0);
        dock.input(UiInput::Hover(Some(ID_PILL_BASE)), &cx(&FakeText));
        dock.on_frame(0.2, &cx(&FakeText));
        assert_eq!(dock.pill_rect(0).left, before_hover.left);

        // 1) 紧贴左边缘松手（距目标边 <= 56 DIP）：无需驻留，立即平滑吸附到左边缘。
        let t0 = Instant::now();
        let cx_at = |now: Instant| Cx {
            now,
            dpi: 96,
            area: PxRect::default(),
            text: &FakeText,
        };
        let dock_w = DOCK_DIP_WIDTH as i32;
        let ops = dock.window_event(
            WindowEvent::SystemDragEnded {
                bounds: PxRect::new(60, 220, dock_w, 108),
            },
            &cx_at(t0),
        );
        assert!(ops.iter().any(|op| matches!(
            op,
            WindowOp::Action(DockAction::BoundsChanged {
                bounds: r,
                custom_pos: Some((14, 220)),
                edge: DockEdge::Left,
                ..
            }) if r.x == 60 && r.y == 220 && r.width == dock_w
        )));
        assert!(dock.anchored_left());
        assert_eq!(OverlayModel::<FakeText>::next_wakeup(&dock, t0), None);
        assert!(OverlayModel::<FakeText>::wants_frames(&dock, t0));
        // 推进平滑吸附动画后精准落位到左边缘，并保持宽度不变。
        let settled_t = t0 + Duration::from_millis(500);
        let settled_ops = dock.on_frame(0.5, &cx_at(settled_t));
        assert_eq!(dock.animated_bounds().x, 14);
        assert_eq!(dock.animated_bounds().y, 220);
        assert_eq!(dock.animated_bounds().width, dock_w);
        assert!(settled_ops.iter().any(|op| matches!(
            op,
            WindowOp::Action(DockAction::BoundsChanged {
                bounds: r,
                edge: DockEdge::Left,
                ..
            }) if r.x == 14 && r.y == 220 && r.width == dock_w
        )));

        let predicted =
            predict_dock_pill_screen_rect(Some((14, 220)), DockEdge::Left, WORK, 1, 0, 1.0);
        assert_eq!((predicted.x, predicted.y), (14 + PAD_X as i32, 220 + PAD_Y as i32));

        // 2) 放在屏幕中间区域松手（距四边 > 140 DIP）：先稳稳原位驻留约 1.15s，到点后再平滑吸附。
        let mid_t = settled_t + Duration::from_millis(100);
        dock.window_event(
            WindowEvent::SystemDragEnded {
                bounds: PxRect::new(820, 320, dock_w, 108),
            },
            &cx_at(mid_t),
        );
        let wakeup = OverlayModel::<FakeText>::next_wakeup(&dock, mid_t)
            .expect("center drop should schedule delayed snap wakeup");
        assert!(wakeup.saturating_duration_since(mid_t) >= Duration::from_secs(1));
        // 驻留期间保持原位不提前滑动。
        dock.on_frame(0.2, &cx_at(mid_t + Duration::from_millis(400)));
        assert_eq!((dock.animated_bounds().x, dock.animated_bounds().y), (820, 320));
        // 超过驻留时间后平滑吸附到最近的上边缘（320 - 14 < 1040 - 14 - 108 - 320）。
        let after_delay = wakeup + Duration::from_millis(10);
        assert!(OverlayModel::<FakeText>::wants_frames(&dock, after_delay));
        dock.on_frame(0.5, &cx_at(after_delay));
        assert_eq!((dock.animated_bounds().x, dock.animated_bounds().y), (820, EDGE as i32));
        assert_eq!(dock.animated_bounds().width, dock_w);

        // 3) 拖出工作区外侧松手：无驻留延迟，立即平滑回弹贴边。
        let out_t = after_delay + Duration::from_millis(50);
        dock.window_event(
            WindowEvent::SystemDragEnded {
                bounds: PxRect::new(WORK.right() + 80, 420, dock_w, 108),
            },
            &cx_at(out_t),
        );
        assert_eq!(OverlayModel::<FakeText>::next_wakeup(&dock, out_t), None);
        assert!(OverlayModel::<FakeText>::wants_frames(&dock, out_t));

        // 4) 拖到靠近底部：吸附下边缘，且新增气泡增高后仍紧贴下边缘向上生长。
        let bot_t = after_delay + Duration::from_millis(100);
        let bottom_ops = dock.window_event(
            WindowEvent::SystemDragEnded {
                bounds: PxRect::new(900, 880, dock_w, 108),
            },
            &cx_at(bot_t),
        );
        assert!(bottom_ops.iter().any(|op| matches!(
            op,
            WindowOp::Action(DockAction::BoundsChanged {
                custom_pos: Some((900, y)),
                edge: DockEdge::Bottom,
                ..
            }) if y + 108 == WORK.bottom() - EDGE as i32
        )));
        dock.on_frame(0.5, &cx_at(bot_t + Duration::from_millis(500)));
        assert_eq!(dock.animated_bounds().bottom(), WORK.bottom() - EDGE as i32);

        let sync_ops = dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done), bubble("s2", DockStatus::Done)],
                work: WORK,
            },
            &cx_at(bot_t + Duration::from_millis(600)),
        );
        let moved_rect = sync_ops
            .iter()
            .find_map(|op| match op {
                WindowOp::Action(DockAction::BoundsChanged { bounds, edge: DockEdge::Bottom, .. }) => Some(*bounds),
                _ => None,
            })
            .unwrap();
        assert_eq!(moved_rect.bottom(), WORK.bottom() - EDGE as i32);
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
        assert!(new_op.iter().any(|op| matches!(
            op,
            WindowOp::Action(DockAction::NewSession { add_rect, anchored_left: false })
                if add_rect.width == ADD_SIZE as i32 && add_rect.height == ADD_SIZE as i32
        )));
    }

    #[test]
    fn running_done_and_error_bubbles_align_text_strictly_and_show_question_title() {
        use crate::testing::{Draw, RecordingCanvas};

        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let mut running = bubble("q1", DockStatus::Running);
        running.title = "这个新模型有啥突破？".into();
        let mut unread = bubble("q2", DockStatus::Done);
        unread.title = "总结刚才会议纪要".into();
        unread.unread = true;
        let mut read = bubble("q3", DockStatus::Done);
        read.title = "异步任务怎么取消".into();
        read.unread = false;
        let mut err = bubble("q4", DockStatus::Error);
        err.title = "连接超时重试".into();

        dock.apply(
            DockCommand::Sync {
                bubbles: vec![running, unread, read, err],
                work: WORK,
            },
            &cx(&FakeText),
        );
        dock.transition.advance(1.0);

        let mut canvas = RecordingCanvas::new(96);
        OverlayModel::<FakeText>::draw(&dock, &mut canvas, Instant::now());

        let drawn_texts: Vec<(&str, f32)> = canvas
            .calls
            .iter()
            .filter_map(|call| match call {
                Draw::Text(text, origin, _, _) => Some((text.as_str(), origin.x)),
                _ => None,
            })
            .collect();
        assert_eq!(
            drawn_texts.len(),
            4,
            "四条不同状态气泡都应绘制出各自的提问标题"
        );
        assert_eq!(drawn_texts[0].0, "这个新模型有啥突破？");
        assert_eq!(drawn_texts[1].0, "总结刚才会议纪要");
        assert_eq!(drawn_texts[2].0, "异步任务怎么取消");
        assert_eq!(drawn_texts[3].0, "连接超时重试");
        let expected_x = PAD_X + paint::BUBBLE_TEXT_LEFT;
        for (title, x) in drawn_texts {
            assert!(
                (x - expected_x).abs() < 1e-4,
                "气泡「{title}」文字左缘 {x} 未对齐统一基准 {expected_x}"
            );
        }
    }
}
