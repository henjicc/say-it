//! 语音助手右侧多气泡挂起停靠栏：贴屏幕右缘纵向堆叠的轻盈单行胶囊，外加底部圆形 `+` 按钮。
//!
//! 遵循无外框、少线条、图标优先的设计：不画整体容器底板，只画每一枚独立胶囊与 `+` 圆钮；
//! 运行中的胶囊展示细小旋转弧与底缘细微进度扫光，完成后以柔和绿点标记未读。

use crate::anim::Transition;
use crate::canvas::{Canvas, SvgIcon, TextEngine};
use crate::geom::{Color, Point, PxRect, Rect, Shape, Stroke, Transform};
use crate::look::{Look, Profile, Tone};
use crate::svg::SvgSeg;
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::*;
use std::f32::consts::TAU;
use std::time::Instant;

const PILL_WIDTH: f32 = 188.0;
const PILL_HEIGHT: f32 = 36.0;
const PILL_RADIUS: f32 = 18.0;
const PILL_GAP: f32 = 8.0;
const ADD_SIZE: f32 = 34.0;
const PAD: f32 = 4.0;
const EDGE: f32 = 16.0;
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum DockCommand {
    Sync {
        bubbles: Vec<DockBubble>,
        work: PxRect,
    },
    Hide,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockAction {
    ToggleSession(String),
    CloseSession(String),
    NewSession,
}

pub struct AssistantDock<L> {
    look: Look,
    dpi: u32,
    visible: bool,
    transition: Transition,
    bubbles: Vec<DockBubble>,
    work: PxRect,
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
            work: PxRect::default(),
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
        PILL_WIDTH + PAD * 2.0
    }

    fn dip_height(&self) -> f32 {
        let n = self.bubbles.len().min(MAX_BUBBLES);
        if n == 0 {
            return PAD * 2.0 + ADD_SIZE;
        }
        let pills_h = n as f32 * PILL_HEIGHT + (n.saturating_sub(1)) as f32 * PILL_GAP;
        PAD * 2.0 + pills_h + PILL_GAP + ADD_SIZE
    }

    fn bounds(&self) -> PxRect {
        let scale = self.scale();
        let width = (self.dip_width() * scale).round() as i32;
        let height = (self.dip_height() * scale).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let work = self.work;
        if work.width > 0 && work.height > 0 {
            let x = (work.right() - width - edge).max(work.x + edge);
            let preferred_y = work.y + ((work.height - height) as f32 * 0.42).round() as i32;
            let y = preferred_y
                .max(work.y + edge)
                .min((work.bottom() - height - edge).max(work.y + edge));
            PxRect::new(x, y, width, height)
        } else {
            PxRect::new(0, 0, width, height)
        }
    }

    fn pill_rect(&self, index: usize) -> Rect {
        let top = PAD + index as f32 * (PILL_HEIGHT + PILL_GAP);
        Rect::new(PAD, top, PAD + PILL_WIDTH, top + PILL_HEIGHT)
    }

    fn close_rect(&self, index: usize) -> Rect {
        let pill = self.pill_rect(index);
        let size = 20.0;
        let top = (pill.top + pill.bottom - size) * 0.5;
        Rect::new(pill.right - 8.0 - size, top, pill.right - 8.0, top + size)
    }

    fn add_rect(&self) -> Rect {
        let n = self.bubbles.len().min(MAX_BUBBLES);
        let top = if n == 0 {
            PAD
        } else {
            PAD + n as f32 * PILL_HEIGHT + n as f32 * PILL_GAP
        };
        Rect::new(
            PAD + PILL_WIDTH - ADD_SIZE,
            top,
            PAD + PILL_WIDTH,
            top + ADD_SIZE,
        )
    }

    fn has_running(&self) -> bool {
        self.bubbles.iter().any(|b| b.status == DockStatus::Running)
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
                self.bubbles = bubbles.into_iter().take(MAX_BUBBLES).collect();
                if self.bubbles.is_empty() {
                    self.hover = None;
                    self.pressed = None;
                    return if self.transition.hide() {
                        vec![WindowOp::SetInteractive(false)]
                    } else {
                        self.visible = false;
                        vec![WindowOp::Hide]
                    };
                }
                self.visible = true;
                self.transition.show();
                vec![
                    WindowOp::SetBounds(self.bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ]
            }
            DockCommand::Hide => {
                self.bubbles.clear();
                self.hover = None;
                self.pressed = None;
                if self.transition.hide() {
                    vec![WindowOp::SetInteractive(false)]
                } else {
                    self.visible = false;
                    vec![WindowOp::Hide]
                }
            }
        }
    }

    fn input(&mut self, input: UiInput, _: &Cx<'_, T>) -> Ops<DockAction> {
        let mut ops = Vec::new();
        match input {
            UiInput::Hover(id) => {
                self.hover = id;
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
            WindowEvent::DpiChanged { dpi, .. } if dpi != 0 && dpi != self.dpi => {
                self.dpi = dpi;
                vec![WindowOp::SetBounds(self.bounds()), WindowOp::Redraw]
            }
            _ => Vec::new(),
        }
    }

    fn set_look(&mut self, look: &Look) -> Ops<DockAction> {
        self.look = *look;
        vec![WindowOp::Redraw]
    }

    fn on_frame(&mut self, _: f32, cx: &Cx<'_, T>) -> Ops<DockAction> {
        let (_, finished) = self.transition.tick(cx.now);
        let mut ops = Vec::new();
        if finished && self.transition.is_fully_hidden() {
            self.visible = false;
            ops.push(WindowOp::Hide);
        }
        ops.push(WindowOp::Redraw);
        ops
    }

    fn wants_frames(&self, _: Instant) -> bool {
        self.transition.is_animating() || (self.visible && self.has_running())
    }

    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        self.visible.then(|| FrameSpec {
            bounds: self.bounds(),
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
            Color::new(1.0, 1.0, 1.0, 0.94)
        } else {
            Color::new(28.0 / 255.0, 28.0 / 255.0, 32.0 / 255.0, 0.92)
        };
        let pill_hover_bg = if light {
            Color::new(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 0.98)
        } else {
            Color::new(38.0 / 255.0, 39.0 / 255.0, 46.0 / 255.0, 0.96)
        };
        let border = if light {
            Color::new(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.11)
        } else {
            Color::new(1.0, 1.0, 1.0, 0.12)
        };
        let fg = if light {
            Color::new(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.92)
        } else {
            Color::new(241.0 / 255.0, 245.0 / 255.0, 249.0 / 255.0, 0.92)
        };
        let subtle = if light {
            Color::new(100.0 / 255.0, 116.0 / 255.0, 139.0 / 255.0, 0.85)
        } else {
            Color::new(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.85)
        };
        let green = Color::new(52.0 / 255.0, 199.0 / 255.0, 89.0 / 255.0, 1.0);
        let red = Color::new(248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0, 1.0);

        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
        let hovered_idx = self.hovered_pill_index();

        for (index, bubble) in self.bubbles.iter().enumerate() {
            let rect = self.pill_rect(index);
            let is_hovered = hovered_idx == Some(index);
            let bg = if is_hovered { pill_hover_bg } else { pill_bg };
            canvas.fill_rounded_rect(rect, PILL_RADIUS, bg);

            let stroke_color = if bubble.expanded {
                Color::new(accent_soft.r, accent_soft.g, accent_soft.b, 0.52)
            } else {
                border
            };
            canvas.stroke_rounded_rect(
                Rect::new(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5),
                PILL_RADIUS - 0.5,
                stroke_color,
                Stroke::plain(1.0),
            );

            // 左侧状态指示：运行中为细旋转弧，未读完成为绿点，已读为柔和灰点，出错为红点。
            let indicator = Point::new(rect.left + 17.0, (rect.top + rect.bottom) * 0.5);
            match bubble.status {
                DockStatus::Running => {
                    let r = 5.0;
                    canvas.stroke_circle(
                        indicator,
                        r,
                        Color::new(accent_soft.r, accent_soft.g, accent_soft.b, 0.22),
                        Stroke::plain(1.6),
                    );
                    let start = (elapsed * 3.8) % TAU;
                    let sweep = TAU * 0.32;
                    let from = Point::new(indicator.x + r * start.cos(), indicator.y + r * start.sin());
                    let to = Point::new(
                        indicator.x + r * (start + sweep).cos(),
                        indicator.y + r * (start + sweep).sin(),
                    );
                    canvas.stroke_path(
                        &[
                            SvgSeg::Move(from.x, from.y),
                            SvgSeg::Arc {
                                x: to.x,
                                y: to.y,
                                rx: r,
                                ry: r,
                                rotation: 0.0,
                                large: false,
                                sweep: true,
                            },
                        ],
                        accent_soft,
                        Stroke::round(1.6),
                    );
                }
                DockStatus::Done if bubble.unread => {
                    canvas.fill_circle(indicator, 3.5, green);
                }
                DockStatus::Done => {
                    canvas.fill_circle(indicator, 3.0, Color::new(subtle.r, subtle.g, subtle.b, 0.55));
                }
                DockStatus::Error => {
                    canvas.fill_circle(indicator, 3.5, red);
                }
                DockStatus::Idle => {
                    canvas.stroke_circle(
                        indicator,
                        3.5,
                        Color::new(subtle.r, subtle.g, subtle.b, 0.65),
                        Stroke::plain(1.3),
                    );
                }
            }

            // 单行标题 / 当前步骤。
            let label = if bubble.status == DockStatus::Running && !bubble.step.trim().is_empty() {
                bubble.step.as_str()
            } else if !bubble.title.trim().is_empty() {
                bubble.title.as_str()
            } else {
                "新对话"
            };
            let right_limit = if is_hovered {
                rect.right - 30.0
            } else {
                rect.right - 14.0
            };
            paint::label(
                canvas,
                label,
                &paint::label_style(12.5, if bubble.unread || bubble.expanded { 600 } else { 400 }),
                Rect::new(rect.left + 30.0, rect.top, right_limit, rect.bottom),
                fg,
            );

            // 悬停时右侧浮现轻量关闭 × 按钮。
            if is_hovered {
                let close = self.close_rect(index);
                let close_id = ID_CLOSE_BASE + index as u16;
                if self.hover == Some(close_id) {
                    canvas.fill_rounded_rect(
                        close,
                        10.0,
                        Color::new(fg.r, fg.g, fg.b, if light { 0.08 } else { 0.12 }),
                    );
                }
                let cx = (close.left + close.right) * 0.5;
                let cy = (close.top + close.bottom) * 0.5;
                canvas.save();
                canvas.concat_transform(Transform {
                    scale: 12.0 / 24.0,
                    dx: cx - 6.0,
                    dy: cy - 6.0,
                });
                canvas.stroke_icon(
                    &CLOSE_ICON,
                    if self.hover == Some(close_id) { fg } else { subtle },
                    Stroke::round(2.0),
                );
                canvas.restore();
            }

            // 运行中底部细微进度扫光。
            if bubble.status == DockStatus::Running {
                let track_left = rect.left + 16.0;
                let track_w = rect.width() - 32.0;
                let bar_w = track_w * 0.36;
                let phase = (elapsed * 0.65) % 1.0;
                let bar_x = track_left + (track_w - bar_w) * phase;
                canvas.fill_rounded_rect(
                    Rect::new(bar_x, rect.bottom - 2.2, bar_x + bar_w, rect.bottom - 0.6),
                    0.8,
                    Color::new(accent_soft.r, accent_soft.g, accent_soft.b, 0.72),
                );
            }
        }

        // 底部圆形纯图标 `+` 按钮。
        let add = self.add_rect();
        let add_hovered = self.hover == Some(ID_NEW);
        let add_center = Point::new((add.left + add.right) * 0.5, (add.top + add.bottom) * 0.5);
        canvas.fill_circle(add_center, ADD_SIZE * 0.5, if add_hovered { pill_hover_bg } else { pill_bg });
        canvas.stroke_circle(
            add_center,
            ADD_SIZE * 0.5 - 0.5,
            if add_hovered {
                Color::new(accent_soft.r, accent_soft.g, accent_soft.b, 0.45)
            } else {
                border
            },
            Stroke::plain(1.0),
        );
        canvas.save();
        canvas.concat_transform(Transform {
            scale: 15.0 / 24.0,
            dx: add_center.x - 7.5,
            dy: add_center.y - 7.5,
        });
        canvas.stroke_icon(&PLUS_ICON, if add_hovered { fg } else { subtle }, Stroke::round(2.0));
        canvas.restore();
    }

    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        if !self.visible {
            return map;
        }
        for index in 0..self.bubbles.len().min(MAX_BUBBLES) {
            map.push(ID_PILL_BASE + index as u16, self.pill_rect(index), HitKind::Button);
            map.push(ID_CLOSE_BASE + index as u16, self.close_rect(index), HitKind::Button);
        }
        map.push(ID_NEW, self.add_rect(), HitKind::Button);
        map.set_hover(self.hover);
        map
    }

    fn glass(&self) -> Vec<Shape> {
        if self.look.profile != Profile::Css || self.look.glass.is_none() || !self.visible {
            return Vec::new();
        }
        let mut shapes: Vec<Shape> = (0..self.bubbles.len().min(MAX_BUBBLES))
            .map(|index| Shape::RoundedRect {
                rect: self.pill_rect(index),
                radius: PILL_RADIUS,
            })
            .collect();
        shapes.push(Shape::RoundedRect {
            rect: self.add_rect(),
            radius: ADD_SIZE * 0.5,
        });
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
            step: "联网检索中…".into(),
            status,
            unread: status == DockStatus::Done,
            expanded: false,
        }
    }

    #[test]
    fn pins_to_right_edge_and_animates_only_while_running() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let ops = dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("a", DockStatus::Running), bubble("b", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let bounds = ops
            .iter()
            .find_map(|op| match op {
                WindowOp::SetBounds(b) => Some(*b),
                _ => None,
            })
            .unwrap();
        assert_eq!(bounds.x + bounds.width, 1920 - EDGE as i32);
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
    fn dispatches_toggle_close_and_new_session_actions() {
        let mut dock = AssistantDock::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        dock.apply(
            DockCommand::Sync {
                bubbles: vec![bubble("s1", DockStatus::Done)],
                work: WORK,
            },
            &cx(&FakeText),
        );
        let toggle = dock.input(UiInput::Click(ID_PILL_BASE), &cx(&FakeText));
        assert!(toggle.contains(&WindowOp::Action(DockAction::ToggleSession("s1".into()))));
        let close = dock.input(UiInput::Click(ID_CLOSE_BASE), &cx(&FakeText));
        assert!(close.contains(&WindowOp::Action(DockAction::CloseSession("s1".into()))));
        let new_op = dock.input(UiInput::Click(ID_NEW), &cx(&FakeText));
        assert!(new_op.contains(&WindowOp::Action(DockAction::NewSession)));
    }
}
