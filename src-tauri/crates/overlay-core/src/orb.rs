use crate::anim::{ease_out_cubic, Transition};
use crate::canvas::{Canvas, SvgIcon, TextEngine};
use crate::geom::{Color, Point, PxRect, Rect, Stroke, Transform};
use crate::look::{Look, Tone};
use crate::svg::SvgSeg;
use crate::ui::gesture::exceeds_drag_threshold;
use crate::ui::paint::LevelBars;
use crate::window::*;
use std::time::Instant;

/// 创建时的占位边长；首次 configure 会立刻改成真实尺寸。
const DEFAULT_SIZE: i32 = 64;
/// 图标区占球边长的比例。
const ICON_RATIO: f32 = 0.43;
/// 麦克风图标的路径四周留白较多，略放大以接近其他图标的视觉尺寸。
const MIC_RATIO: f32 = 0.46;
pub(crate) const ORB_WAVE_AREA_RATIO: f32 = 0.54;
const WAVE_AREA_RATIO: f32 = ORB_WAVE_AREA_RATIO;
const WAVE_AREA_RATIO_HOVER: f32 = 0.594;
const SPINNER_STEP_DEG: f32 = 6.0; // 60fps 下约 0.9s 一圈
/// 相位颜色过渡时长（非高亮 ↔ 高亮不跳变）。
const STYLE_BLEND_S: f32 = 0.15;
/// 波形柱平滑时间常数。
const WAVE_SMOOTH_S: f32 = 0.070;

/// 麦克风图标（SVG path，24x24 viewBox）。
const MIC_SVG_PATH: &str = "M12 15c1.66 0 2.99-1.34 2.99-3L15 6c0-1.66-1.34-3-3-3S9 4.34 9 6v6c0 1.66 1.34 3 3 3m6.08-3c-.42 0-.77.3-.83.71c-.37 2.61-2.72 4.39-5.25 4.39s-4.88-1.77-5.25-4.39a.84.84 0 0 0-.83-.71c-.52 0-.92.46-.85.97c.46 2.97 2.96 5.3 5.93 5.75V21c0 .55.45 1 1 1s1-.45 1-1v-2.28c2.96-.43 5.47-2.78 5.93-5.75a.857.857 0 0 0-.85-.97";
/// 纯本地模式盾牌微标（24×24 viewBox）。
const LOCAL_BADGE_PATH: &str = "M12 3L5 6v6c0 4.5 3 7.8 7 9c4-1.2 7-4.5 7-9V6l-7-3z";
/// 纯云端模式云朵微标（24×24 viewBox）。
const CLOUD_BADGE_PATH: &str = "M17.5 19H7a4 4 0 0 1-.4-7.98A5.5 5.5 0 0 1 17.3 9.2A3.8 3.8 0 0 1 17.5 19z";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OrbExecutionMode {
    #[default]
    Custom,
    Local,
    Cloud,
}

// 随主窗口色调切换的悬浮球配色：亮色为纯白浮球配深灰/品牌蓝图标，暗色为深灰蓝球配浅色图标。
const BG_ALPHA_LIGHT: f32 = 0.97;
const BG_ALPHA_DARK: f32 = 0.96;
const OUTLINE_ALPHA_LIGHT: f32 = 0.16;
const OUTLINE_ALPHA_LIGHT_STRONG: f32 = 0.55;
const OUTLINE_ALPHA_DARK: f32 = 0.24;
const OUTLINE_ALPHA_DARK_STRONG: f32 = 0.44;
/// 空闲时图标略淡，悬停或有事发生时提到全亮。
const ICON_ALPHA_IDLE: f32 = 0.78;
const ICON_ALPHA_CANCELLED: f32 = 0.6;

fn orb_bg(look: &Look) -> ((u8, u8, u8), f32) {
    if look.theme.tone == Tone::Light {
        ((255, 255, 255), BG_ALPHA_LIGHT)
    } else {
        ((24, 27, 34), BG_ALPHA_DARK)
    }
}

fn orb_fg(look: &Look) -> (u8, u8, u8) {
    if look.theme.tone == Tone::Light {
        (15, 23, 42)
    } else {
        (241, 245, 249)
    }
}

fn orb_accent(look: &Look) -> (u8, u8, u8) {
    let [r, g, b] = look.theme.accent;
    (r, g, b)
}

fn orb_outline(look: &Look) -> (u8, u8, u8) {
    if look.theme.tone == Tone::Light {
        (15, 23, 42)
    } else {
        (255, 255, 255)
    }
}

fn orb_warn(look: &Look) -> (u8, u8, u8) {
    if look.theme.tone == Tone::Light {
        (217, 119, 6)
    } else {
        (251, 191, 36)
    }
}

fn orb_error(look: &Look) -> (u8, u8, u8) {
    if look.theme.tone == Tone::Light {
        (220, 38, 38)
    } else {
        (248, 113, 113)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbPhase {
    Idle,
    Armed,
    Moving,
    Positioning,
    Recording,
    Processing,
    SmartProcessing,
    Success,
    Fallback,
    Error,
    Cancelled,
    Busy,
    Submitting,
    Submitted,
}

impl OrbPhase {
    pub fn from_str(phase: &str) -> Option<Self> {
        Some(match phase {
            "idle" => Self::Idle,
            "armed" => Self::Armed,
            "moving" => Self::Moving,
            "positioning" => Self::Positioning,
            "recording" => Self::Recording,
            "processing" => Self::Processing,
            "smartProcessing" => Self::SmartProcessing,
            "success" => Self::Success,
            "fallback" => Self::Fallback,
            "error" => Self::Error,
            "cancelled" => Self::Cancelled,
            "busy" => Self::Busy,
            "submitting" => Self::Submitting,
            "submitted" => Self::Submitted,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Armed => "armed",
            Self::Moving => "moving",
            Self::Positioning => "positioning",
            Self::Recording => "recording",
            Self::Processing => "processing",
            Self::SmartProcessing => "smartProcessing",
            Self::Success => "success",
            Self::Fallback => "fallback",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
            Self::Busy => "busy",
            Self::Submitting => "submitting",
            Self::Submitted => "submitted",
        }
    }

    /// 用户随时能拖走悬浮球，只有程序正在摆放它（移动、定位）时不行。
    pub fn draggable(self) -> bool {
        !matches!(self, Self::Moving | Self::Positioning)
    }
    /// floating-orb.tsx 的 loading || busy：这些相位显示旋转弧线。
    pub fn is_spinner(self) -> bool {
        matches!(
            self,
            Self::Positioning
                | Self::Processing
                | Self::SmartProcessing
                | Self::Submitting
                | Self::Busy
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    SetRect {
        x: i32,
        y: i32,
        size: i32,
    },
    MoveTo {
        x: i32,
        y: i32,
    },
    /// 在原生帧时钟上平滑移动到目标位置（VSync 60+ 帧），替代异步 sleep 循环的抖动位移。
    AnimateTo {
        x: i32,
        y: i32,
        duration_ms: u32,
    },
    SetOpacity(f32),
    Show,
    Hide,
    SetInteractive(bool),
    SetState {
        phase: OrbPhase,
        transient: bool,
        can_submit: bool,
    },
    SetWaveform {
        level: f32,
        peaks: Vec<f32>,
    },
    SetExecutionMode(OrbExecutionMode),
}

#[derive(Clone, Copy, PartialEq)]
struct OrbStyle {
    icon: (u8, u8, u8),
    icon_alpha: f32,
    border: (u8, u8, u8),
    border_alpha: f32,
}

impl OrbStyle {
    fn lerp(self, other: OrbStyle, t: f32) -> OrbStyle {
        let mix = |a: (u8, u8, u8), b: (u8, u8, u8)| {
            (
                (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
                (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
                (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
            )
        };
        OrbStyle {
            icon: mix(self.icon, other.icon),
            icon_alpha: self.icon_alpha + (other.icon_alpha - self.icon_alpha) * t,
            border: mix(self.border, other.border),
            border_alpha: self.border_alpha + (other.border_alpha - self.border_alpha) * t,
        }
    }
}

/// 各相位的图标颜色与描边强弱。
fn phase_style(phase: OrbPhase, hovering: bool, look: &Look) -> OrbStyle {
    let light = look.theme.tone == Tone::Light;
    let accent = orb_accent(look);
    let outline = orb_outline(look);
    let outline_base = if light { OUTLINE_ALPHA_LIGHT } else { OUTLINE_ALPHA_DARK };
    let outline_strong = if light {
        OUTLINE_ALPHA_LIGHT_STRONG
    } else {
        OUTLINE_ALPHA_DARK_STRONG
    };
    let lit = OrbStyle {
        icon: orb_fg(look),
        icon_alpha: 1.0,
        border: outline,
        border_alpha: outline_base,
    };
    match phase {
        OrbPhase::Idle if hovering => OrbStyle {
            icon: if light { accent } else { lit.icon },
            border: if light { accent } else { outline },
            border_alpha: outline_strong,
            ..lit
        },
        OrbPhase::Idle => OrbStyle {
            icon_alpha: ICON_ALPHA_IDLE,
            ..lit
        },
        OrbPhase::Armed => OrbStyle {
            icon: if light { accent } else { lit.icon },
            border: if light { accent } else { outline },
            border_alpha: outline_strong,
            ..lit
        },
        OrbPhase::Recording => OrbStyle {
            icon: if light { accent } else { lit.icon },
            border: if light { accent } else { outline },
            border_alpha: if hovering || light { outline_strong } else { outline_base },
            ..lit
        },
        OrbPhase::Success => OrbStyle {
            icon: if light { accent } else { lit.icon },
            border: if hovering && light { accent } else { outline },
            border_alpha: if hovering { outline_strong } else { outline_base },
            ..lit
        },
        OrbPhase::Processing | OrbPhase::SmartProcessing | OrbPhase::Submitting => OrbStyle {
            icon: if light { accent } else { lit.icon },
            ..lit
        },
        OrbPhase::Submitted => OrbStyle {
            icon: if light { accent } else { lit.icon },
            ..lit
        },
        OrbPhase::Busy | OrbPhase::Fallback => OrbStyle {
            icon: orb_warn(look),
            ..lit
        },
        OrbPhase::Error => OrbStyle {
            icon: orb_error(look),
            ..lit
        },
        OrbPhase::Cancelled => OrbStyle {
            icon_alpha: ICON_ALPHA_CANCELLED,
            ..lit
        },
        _ => lit,
    }
}

/// 左键动作，与 interaction.ts 的 OrbClickAction 一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbClickAction {
    Activate,
    Stop,
    Submit,
    ShowError,
}

/// 移植自 interaction.ts 的 floatingOrbClickAction。
/// 无快捷回车的完成态、兜底复制或取消态均允许直接再点一次开启新一轮识别；
/// 回车发送后的短暂反馈期（submitted）不响应点击，防止连点误开录，结束后回到待命/空闲态即可续录。
pub fn orb_click_action(phase: &str, can_submit: bool) -> Option<OrbClickAction> {
    match phase {
        "idle" | "armed" | "fallback" | "cancelled" => Some(OrbClickAction::Activate),
        "recording" => Some(OrbClickAction::Stop),
        "success" if can_submit => Some(OrbClickAction::Submit),
        "success" => Some(OrbClickAction::Activate),
        "error" => Some(OrbClickAction::ShowError),
        _ => None,
    }
}

/// 右键动作，与 interaction.ts 的 OrbContextAction 一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbContextAction {
    Cancel,
    DismissSubmit,
    DismissError,
    Menu,
}

/// 移植自 interaction.ts 的 floatingOrbContextAction。
pub fn orb_context_action(
    phase: &str,
    can_submit: bool,
    transient: bool,
) -> Option<OrbContextAction> {
    if phase == "error" {
        return Some(OrbContextAction::DismissError);
    }
    // 和 Esc 一样，录音、识别、智能处理中都能立刻取消。
    if matches!(phase, "recording" | "processing" | "smartProcessing") {
        return Some(OrbContextAction::Cancel);
    }
    if phase == "success" && can_submit {
        return Some(OrbContextAction::DismissSubmit);
    }
    // 临时手势球仅在触发识别后的收尾反馈态下右键立刻收起；
    // 尚未触发识别的待命态（armed）与常驻空闲态（idle）一样打开右键设置面板。
    if transient && matches!(phase, "submitted" | "success" | "fallback" | "cancelled") {
        return Some(OrbContextAction::DismissSubmit);
    }
    if (phase == "idle" && !transient) || phase == "armed" {
        return Some(OrbContextAction::Menu);
    }
    None
}

/// 波形柱数量，与 floating-orb/waveform.ts 的 WAVE_BAR_COUNT 一致。
pub const ORB_WAVE_BAR_COUNT: usize = 5;

/// 每根波形柱的基础高度占比，与 floating-orb.css 的 --bar-height 对应
/// （第 3 根使用默认的 74%）。
pub const ORB_WAVE_BAR_HEIGHTS: [f32; ORB_WAVE_BAR_COUNT] = [0.47, 0.64, 0.74, 0.64, 0.47];

/// 波形柱最小缩放，与 OrbWaveform 的 `max(0.18, level)` 一致。
pub const ORB_WAVE_BAR_MIN_SCALE: f32 = 0.18;

/// 与 floating-orb.tsx 的波形投影一致：peaks 逐个过 floatingOrbWaveScale 后取
/// 最后 WAVE_BAR_COUNT 个，不足的位置用整体 level（同样过曲线）补齐。
pub fn orb_wave_levels(level: f32, peaks: &[f32]) -> [f32; ORB_WAVE_BAR_COUNT] {
    use crate::indicator::wave_scale;
    let mut levels_out = [wave_scale(level); ORB_WAVE_BAR_COUNT];
    let take = peaks.len().min(ORB_WAVE_BAR_COUNT);
    for (index, value) in peaks[peaks.len() - take..].iter().enumerate() {
        levels_out[index] = wave_scale(*value);
    }
    levels_out
}

pub(crate) const ORB_WAVE_BARS: LevelBars = LevelBars {
    bar_ratio: 0.1,
    gap_ratio: 0.08,
    heights: &ORB_WAVE_BAR_HEIGHTS,
    min_scale: ORB_WAVE_BAR_MIN_SCALE,
};
const WAVE_BARS: LevelBars = ORB_WAVE_BARS;

/// 悬浮球交给主应用的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbAction {
    Click(OrbClickAction),
    Context(OrbContextAction),
    DragStarted,
    DragFinished,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_action_matches_interaction_ts() {
        assert_eq!(
            orb_click_action("idle", false),
            Some(OrbClickAction::Activate)
        );
        assert_eq!(
            orb_click_action("armed", false),
            Some(OrbClickAction::Activate)
        );
        assert_eq!(
            orb_click_action("recording", false),
            Some(OrbClickAction::Stop)
        );
        assert_eq!(
            orb_click_action("success", true),
            Some(OrbClickAction::Submit)
        );
        assert_eq!(
            orb_click_action("success", false),
            Some(OrbClickAction::Activate)
        );
        for phase in ["fallback", "cancelled"] {
            assert_eq!(
                orb_click_action(phase, false),
                Some(OrbClickAction::Activate),
                "{phase}"
            );
        }
        assert_eq!(
            orb_click_action("error", false),
            Some(OrbClickAction::ShowError)
        );
        for phase in [
            "processing",
            "smartProcessing",
            "submitting",
            "submitted",
            "moving",
            "positioning",
            "busy",
        ] {
            assert_eq!(orb_click_action(phase, true), None, "{phase}");
        }
    }

    #[test]
    fn context_action_matches_interaction_ts() {
        assert_eq!(
            orb_context_action("error", false, false),
            Some(OrbContextAction::DismissError)
        );
        assert_eq!(
            orb_context_action("recording", false, false),
            Some(OrbContextAction::Cancel)
        );
        assert_eq!(
            orb_context_action("success", true, false),
            Some(OrbContextAction::DismissSubmit)
        );
        assert_eq!(orb_context_action("success", false, false), None);
        assert_eq!(
            orb_context_action("idle", false, false),
            Some(OrbContextAction::Menu)
        );
        // 瞬时球（鼠标手势）的 idle 不打开菜单；未触发识别的 armed 打开右键菜单，
        // 识别收尾反馈态（如 submitted）右键可直接秒收起。
        assert_eq!(orb_context_action("idle", false, true), None);
        assert_eq!(
            orb_context_action("armed", false, true),
            Some(OrbContextAction::Menu)
        );
        assert_eq!(
            orb_context_action("armed", false, false),
            Some(OrbContextAction::Menu)
        );
        assert_eq!(
            orb_context_action("submitted", false, true),
            Some(OrbContextAction::DismissSubmit)
        );
        assert_eq!(
            orb_context_action("processing", false, false),
            Some(OrbContextAction::Cancel)
        );
    }

    #[test]
    fn wave_levels_take_the_last_peaks_and_fill_with_level() {
        use crate::indicator::wave_scale;
        assert_eq!(orb_wave_levels(0.25, &[]), [0.9; ORB_WAVE_BAR_COUNT]);
        let levels = orb_wave_levels(0.0, &[1.0, 0.0]);
        assert_eq!(levels[0], 1.0);
        assert_eq!(levels[1], 0.0);
        assert_eq!(levels[2], 0.0);
        // 6 个峰值取最后 5 个，并逐个过响度曲线。
        let levels = orb_wave_levels(0.0, &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
        assert_eq!(levels[0], wave_scale(0.2));
        assert_eq!(levels[4], 1.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbHit {
    pub phase: OrbPhase,
    pub transient: bool,
    pub can_submit: bool,
    pub dpi: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbInput {
    Hover(bool),
}

#[derive(Debug, Default)]
pub struct OrbPointer {
    press: Option<(i32, i32)>,
    dragged: bool,
    hovering: bool,
}
impl PointerModel for OrbPointer {
    type Hit = OrbHit;
    type Input = OrbInput;
    type Action = OrbAction;
    fn event(
        &mut self,
        event: PointerEvent,
        hit: &OrbHit,
    ) -> Vec<PointerStep<OrbAction, OrbInput>> {
        let mut steps = Vec::new();
        match event {
            PointerEvent::LeftDown { screen, .. } => {
                self.press = Some(screen);
                self.dragged = false;
            }
            PointerEvent::Move { screen, .. } => {
                if !self.hovering {
                    self.hovering = true;
                    steps.push(PointerStep::Op(WindowOp::TrackMouseLeave));
                    steps.push(PointerStep::Model(OrbInput::Hover(true)));
                }
                if let Some((x, y)) = self.press {
                    if !self.dragged && hit.phase.draggable() {
                        let dpr = f64::from(hit.dpi) / 96.0;
                        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
                        if exceeds_drag_threshold(
                            f64::from(screen.0 - x) / dpr,
                            f64::from(screen.1 - y) / dpr,
                        ) {
                            self.dragged = true;
                            steps.push(PointerStep::Op(WindowOp::Action(OrbAction::DragStarted)));
                            steps.push(PointerStep::Op(WindowOp::BeginSystemDrag));
                        }
                    }
                }
            }
            PointerEvent::LeftUp { .. } => {
                let action = if self.dragged || self.press.is_none() {
                    None
                } else {
                    orb_click_action(hit.phase.as_str(), hit.can_submit)
                };
                self.press = None;
                self.dragged = false;
                if let Some(action) = action {
                    steps.push(PointerStep::Op(WindowOp::Action(OrbAction::Click(action))));
                }
            }
            PointerEvent::RightUp { .. } => {
                if let Some(action) =
                    orb_context_action(hit.phase.as_str(), hit.can_submit, hit.transient)
                {
                    steps.push(PointerStep::Op(WindowOp::Action(OrbAction::Context(
                        action,
                    ))));
                }
            }
            PointerEvent::Leave => {
                self.hovering = false;
                steps.push(PointerStep::Model(OrbInput::Hover(false)));
            }
            PointerEvent::CaptureLost => {
                self.press = None;
                self.dragged = false;
            }
        }
        steps
    }
    fn cursor(&self, hit: &OrbHit) -> CursorShape {
        if self.dragged {
            CursorShape::Move
        } else if matches!(
            hit.phase,
            OrbPhase::Moving | OrbPhase::Positioning | OrbPhase::Busy
        ) {
            CursorShape::Arrow
        } else {
            CursorShape::Hand
        }
    }
}

/// 供任意线程同步读取的悬浮球请求镜像。可见性只由投递侧按请求写入；矩形由投递侧写入请求，
/// 模型只在移动、有效 DPI 变更和系统拖拽结束时回报几何（移动只改原点），
/// 普通帧和指针消息不得把尚未消费的请求覆盖为旧模型状态。
pub struct OrbMirrors {
    visible: std::sync::atomic::AtomicBool,
    rect: std::sync::Mutex<Option<(i32, i32, i32)>>,
}
impl OrbMirrors {
    pub const fn new() -> Self {
        Self {
            visible: std::sync::atomic::AtomicBool::new(false),
            rect: std::sync::Mutex::new(None),
        }
    }
    pub fn set_visible(&self, visible: bool) {
        self.visible
            .store(visible, std::sync::atomic::Ordering::Release);
    }
    pub fn is_visible(&self) -> bool {
        self.visible.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn set_rect(&self, x: i32, y: i32, size: i32) {
        *self.rect.lock().expect("orb rect mirror poisoned") = Some((x, y, size));
    }
    pub fn move_to(&self, x: i32, y: i32) {
        if let Some(rect) = self.rect.lock().expect("orb rect mirror poisoned").as_mut() {
            rect.0 = x;
            rect.1 = y;
        }
    }
    pub fn rect(&self) -> Option<(i32, i32, i32)> {
        *self.rect.lock().expect("orb rect mirror poisoned")
    }
}
impl Default for OrbMirrors {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug)]
struct MoveAnim {
    from_x: i32,
    from_y: i32,
    to_x: i32,
    to_y: i32,
    elapsed_s: f32,
    duration_s: f32,
}

pub struct Orb {
    mirrors: Option<&'static OrbMirrors>,
    phase: OrbPhase,
    execution_mode: OrbExecutionMode,
    transient: bool,
    can_submit: bool,
    hovering: bool,
    opacity: f32,
    wave_level: f32,
    wave_peaks: Vec<f32>,
    wave_display: [f32; ORB_WAVE_BAR_COUNT],
    wave_phase: f32,
    style_from: OrbStyle,
    style_target: OrbStyle,
    style_blend_start: Option<Instant>,
    spinner_angle: f32,
    move_anim: Option<MoveAnim>,
    dpi: u32,
    bounds: PxRect,
    visible: bool,
    requested_visible: bool,
    transition: Transition,
    look: Look,
}
impl Orb {
    pub fn new(dpi: u32, look: &Look) -> Self {
        Self {
            mirrors: None,
            phase: OrbPhase::Idle,
            execution_mode: OrbExecutionMode::Custom,
            transient: false,
            can_submit: false,
            hovering: false,
            opacity: 1.0,
            wave_level: 0.0,
            wave_peaks: Vec::new(),
            wave_display: [0.0; ORB_WAVE_BAR_COUNT],
            wave_phase: 0.0,
            style_from: phase_style(OrbPhase::Idle, false, look),
            style_target: phase_style(OrbPhase::Idle, false, look),
            style_blend_start: None,
            spinner_angle: 0.0,
            move_anim: None,
            dpi,
            bounds: PxRect::new(0, 0, DEFAULT_SIZE, DEFAULT_SIZE),
            visible: false,
            requested_visible: false,
            transition: Transition::new(false),
            look: *look,
        }
    }
    /// 系统几何回报写入宿主平台的请求镜像。
    pub fn with_mirrors(mut self, mirrors: &'static OrbMirrors) -> Self {
        self.mirrors = Some(mirrors);
        self
    }
    pub fn rect(&self) -> PxRect {
        self.bounds
    }
    /// 逻辑可见性在 Hide 时立即关闭，退场绘制仍可继续。
    pub fn is_visible(&self) -> bool {
        self.requested_visible
    }
    pub fn hovering(&self) -> bool {
        self.hovering
    }
    fn color8(&self, rgb: (u8, u8, u8), alpha: f32) -> Color {
        self.look.color(
            f32::from(rgb.0) / 255.0,
            f32::from(rgb.1) / 255.0,
            f32::from(rgb.2) / 255.0,
            alpha,
        )
    }
    fn blended_style(&self, now: Instant) -> OrbStyle {
        let Some(start) = self.style_blend_start else {
            return self.style_target;
        };
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        let t = (elapsed / STYLE_BLEND_S).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        self.style_from.lerp(self.style_target, eased)
    }
    fn style_blending(&self, now: Instant) -> bool {
        self.style_blend_start
            .is_some_and(|start| now.saturating_duration_since(start).as_secs_f32() < STYLE_BLEND_S)
    }
}
impl<T: TextEngine> OverlayModel<T> for Orb {
    type Command = Command;
    type Action = OrbAction;
    type Pointer = OrbPointer;
    fn apply(&mut self, command: Command, _: &Cx<'_, T>) -> Ops<OrbAction> {
        match command {
            Command::SetRect { x, y, size } => {
                self.move_anim = None;
                self.bounds = PxRect::new(x, y, size, size);
                vec![WindowOp::SetBounds(self.bounds), WindowOp::Redraw]
            }
            Command::MoveTo { x, y } => {
                self.move_anim = None;
                self.bounds.x = x;
                self.bounds.y = y;
                vec![WindowOp::MoveTo { x, y }]
            }
            Command::AnimateTo { x, y, duration_ms } => {
                if duration_ms == 0 || (self.bounds.x == x && self.bounds.y == y) {
                    self.move_anim = None;
                    self.bounds.x = x;
                    self.bounds.y = y;
                    if let Some(mirrors) = self.mirrors {
                        mirrors.move_to(x, y);
                    }
                    vec![WindowOp::MoveTo { x, y }]
                } else {
                    self.move_anim = Some(MoveAnim {
                        from_x: self.bounds.x,
                        from_y: self.bounds.y,
                        to_x: x,
                        to_y: y,
                        elapsed_s: 0.0,
                        duration_s: (duration_ms as f32 / 1000.0).max(0.016),
                    });
                    Vec::new()
                }
            }
            Command::SetOpacity(value) => {
                self.opacity = value;
                vec![WindowOp::Redraw]
            }
            Command::Show => {
                self.visible = true;
                self.requested_visible = true;
                self.transition.show();
                vec![WindowOp::Redraw, WindowOp::RaiseTopmost]
            }
            Command::Hide => {
                self.requested_visible = false;
                if self.transition.hide() {
                    vec![WindowOp::SetInteractive(false)]
                } else {
                    self.visible = false;
                    vec![WindowOp::Hide]
                }
            }
            Command::SetInteractive(value) => vec![WindowOp::SetInteractive(value)],
            Command::SetState {
                phase,
                transient,
                can_submit,
            } => {
                self.phase = phase;
                self.transient = transient;
                self.can_submit = can_submit;
                vec![WindowOp::Redraw]
            }
            Command::SetWaveform { level, peaks } => {
                self.wave_level = level;
                self.wave_peaks = peaks;
                Vec::new()
            }
            Command::SetExecutionMode(mode) => {
                if self.execution_mode != mode {
                    self.execution_mode = mode;
                    vec![WindowOp::Redraw]
                } else {
                    Vec::new()
                }
            }
        }
    }
    fn input(&mut self, input: OrbInput, _: &Cx<'_, T>) -> Ops<OrbAction> {
        let OrbInput::Hover(value) = input;
        self.hovering = value;
        vec![WindowOp::Redraw]
    }
    fn window_event(&mut self, event: WindowEvent, _: &Cx<'_, T>) -> Ops<OrbAction> {
        match event {
            WindowEvent::Moved { x, y } => {
                self.bounds.x = x;
                self.bounds.y = y;
                if let Some(mirrors) = self.mirrors {
                    mirrors.move_to(x, y);
                }
                Vec::new()
            }
            WindowEvent::SystemDragEnded { bounds } => {
                self.bounds = bounds;
                // 先回写镜像再发动作：拖拽结束的处理会读取镜像保存位置。
                if let Some(mirrors) = self.mirrors {
                    mirrors.set_rect(bounds.x, bounds.y, bounds.width);
                }
                vec![WindowOp::Action(OrbAction::DragFinished)]
            }
            WindowEvent::DpiChanged { dpi, suggested } => {
                let old_dpi = self.dpi.max(1);
                if dpi == 0 || dpi == old_dpi {
                    return Vec::new();
                }
                self.dpi = dpi;
                let logical = f64::from(self.bounds.width) * 96.0 / f64::from(old_dpi);
                let size = (logical * f64::from(dpi) / 96.0).round().max(1.0) as i32;
                self.bounds = PxRect::new(suggested.x, suggested.y, size, size);
                if let Some(mirrors) = self.mirrors {
                    mirrors.set_rect(self.bounds.x, self.bounds.y, size);
                }
                vec![WindowOp::SetBounds(self.bounds), WindowOp::Redraw]
            }
            WindowEvent::AreaChanged | WindowEvent::Focus(_) => Vec::new(),
        }
    }
    fn set_look(&mut self, look: &Look) -> Ops<OrbAction> {
        self.look = *look;
        let current = phase_style(self.phase, self.hovering, &self.look);
        self.style_from = current;
        self.style_target = current;
        self.style_blend_start = None;
        vec![WindowOp::Redraw]
    }
    fn on_frame(&mut self, dt: f32, cx: &Cx<'_, T>) -> Ops<OrbAction> {
        let mut target = orb_wave_levels(self.wave_level, &self.wave_peaks);
        if self.phase == OrbPhase::Recording {
            self.wave_phase += dt.clamp(0.0, 0.1);
            // 录音且静音时给予轻微底噪微呼吸，高于 min_scale(0.18) 且低于有效语音值，不改变有声形态。
            for (index, level) in target.iter_mut().enumerate() {
                if *level < 0.05 {
                    let ripple = 0.21
                        + 0.05 * (self.wave_phase * 3.8 + index as f32 * 0.95).sin().abs()
                        + 0.02 * (self.wave_phase * 2.1 + index as f32 * 1.7).cos();
                    *level = ripple.clamp(ORB_WAVE_BAR_MIN_SCALE, 0.28);
                }
            }
        }
        let k = 1.0 - (-dt / WAVE_SMOOTH_S).exp();
        for (display, target) in self.wave_display.iter_mut().zip(target) {
            *display += (target - *display) * k;
        }
        if !self.style_blending(cx.now) {
            self.style_blend_start = None;
        }
        self.spinner_angle = (self.spinner_angle + SPINNER_STEP_DEG) % 360.0;
        let mut moved_only = false;
        if let Some(mut anim) = self.move_anim {
            anim.elapsed_s += dt.clamp(0.0, 0.1);
            let t = (anim.elapsed_s / anim.duration_s).clamp(0.0, 1.0);
            let eased = ease_out_cubic(t);
            self.bounds.x =
                (anim.from_x as f32 + (anim.to_x - anim.from_x) as f32 * eased).round() as i32;
            self.bounds.y =
                (anim.from_y as f32 + (anim.to_y - anim.from_y) as f32 * eased).round() as i32;
            if let Some(mirrors) = self.mirrors {
                mirrors.move_to(self.bounds.x, self.bounds.y);
            }
            if t >= 1.0 {
                self.bounds.x = anim.to_x;
                self.bounds.y = anim.to_y;
                self.move_anim = None;
            } else {
                self.move_anim = Some(anim);
            }
            moved_only = true;
        }
        let (_, finished) = self.transition.tick(cx.now);
        let mut ops = Vec::new();
        if finished && self.transition.is_fully_hidden() {
            self.visible = false;
            self.move_anim = None;
            ops.push(WindowOp::Hide);
        }
        if moved_only && !self.transition.is_animating() && self.style_blend_start.is_none()
            && !self.phase.is_spinner() && self.phase != OrbPhase::Recording
        {
            ops.push(WindowOp::MoveTo {
                x: self.bounds.x,
                y: self.bounds.y,
            });
        } else {
            ops.push(WindowOp::Redraw);
        }
        ops
    }
    fn wants_frames(&self, _: Instant) -> bool {
        (self.visible
            && (self.phase.is_spinner()
                || self.phase == OrbPhase::Recording
                || self.move_anim.is_some()))
            || self.transition.is_animating()
            // 到期也要保留结束帧，由 on_frame 清理过渡并重绘最终颜色。
            || self.style_blend_start.is_some()
    }
    /// 纯淡入淡出或平滑位移且内容像素不变时，宿主直接零重绘更新位置与整窗透明度。
    fn is_static_transition(&self) -> bool {
        (self.transition.is_animating() || self.move_anim.is_some())
            && !self.phase.is_spinner()
            && self.phase != OrbPhase::Recording
            && self.style_blend_start.is_none()
    }
    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if !self.visible {
            return None;
        }
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        if self.phase != OrbPhase::Positioning {
            let desired = phase_style(self.phase, self.hovering, &self.look);
            if desired != self.style_target {
                self.style_from = self.blended_style(cx.now);
                self.style_target = desired;
                self.style_blend_start = Some(cx.now);
            }
        }
        Some(FrameSpec {
            bounds: self.bounds,
            dpi: self.dpi,
            alpha: self.opacity.clamp(0.0, 1.0) * self.transition.visual(),
        })
    }
    fn hit(&self) -> OrbHit {
        OrbHit {
            phase: self.phase,
            transient: self.transient,
            can_submit: self.can_submit,
            dpi: self.dpi,
        }
    }
    fn draw<C: Canvas<Text = T>>(&self, canvas: &mut C, now: Instant) {
        self.draw_face(canvas, now);
    }
}
impl Orb {
    fn draw_face<C: Canvas>(&self, canvas: &mut C, now: Instant) {
        if self.phase == OrbPhase::Positioning {
            return;
        }
        let logical = self.bounds.width as f32 * 96.0 / (self.dpi.max(1) as f32);
        let style = self.blended_style(now);
        let center = logical / 2.0;
        let (bg, bg_alpha) = orb_bg(&self.look);
        // 与 ui::paint::panel 相同的画法：整圆铺底，再向内半个像素画一圈 1 像素的细线。
        canvas.fill_circle(
            Point::new(center, center),
            center,
            self.color8(bg, bg_alpha),
        );
        canvas.stroke_circle(
            Point::new(center, center),
            center - 0.5,
            self.color8(style.border, style.border_alpha),
            Stroke::plain(1.0),
        );
        let area = (
            (logical - logical * ICON_RATIO) / 2.0,
            (logical - logical * ICON_RATIO) / 2.0,
            logical * ICON_RATIO,
        );
        match self.phase {
            OrbPhase::Recording => self.draw_waveform(canvas, logical, style),
            phase if phase.is_spinner() => self.draw_spinner(canvas, logical, style),
            OrbPhase::Success => {
                if self.can_submit {
                    self.draw_enter_arrow(canvas, area, style);
                } else {
                    self.stroke_polyline(canvas, area, &[(20.0, 6.0), (9.0, 17.0), (4.0, 12.0)], style);
                }
            }
            OrbPhase::Submitted => self.draw_enter_arrow(canvas, area, style),
            OrbPhase::Fallback => self.draw_clipboard(canvas, area, style),
            OrbPhase::Cancelled => {
                self.stroke_polyline(canvas, area, &[(6.0, 6.0), (18.0, 18.0)], style);
                self.stroke_polyline(canvas, area, &[(18.0, 6.0), (6.0, 18.0)], style);
            }
            OrbPhase::Error => self.draw_warning(canvas, area, style),
            _ => self.draw_mic(canvas, logical, style),
        }
        // 非自定义运行模式下在球体右下角叠一枚中性同色系微标（不改变悬浮球主色），
        // 仅在空闲/待命态展示，录音或处理中隐藏以免干扰波形与进度反馈。
        if self.execution_mode != OrbExecutionMode::Custom
            && matches!(self.phase, OrbPhase::Idle | OrbPhase::Armed)
        {
            self.draw_mode_badge(canvas, logical, style);
        }
    }
    fn draw_mode_badge<C: Canvas>(&self, canvas: &mut C, logical: f32, style: OrbStyle) {
        let center = logical / 2.0;
        let badge_r = (logical * 0.145).max(4.5);
        let offset = center * 0.44;
        let bx = center + offset;
        let by = center + offset;
        let (bg, _) = orb_bg(&self.look);
        canvas.fill_circle(Point::new(bx, by), badge_r, self.color8(bg, 0.98));
        canvas.stroke_circle(
            Point::new(bx, by),
            badge_r - 0.4,
            self.color8(style.border, (style.border_alpha * 1.35).min(0.65)),
            Stroke::plain(0.85),
        );
        let glyph_size = badge_r * 1.25;
        let scale = glyph_size / 24.0;
        let icon = match self.execution_mode {
            OrbExecutionMode::Local => SvgIcon {
                key: "orb-mode-local",
                d: LOCAL_BADGE_PATH,
            },
            OrbExecutionMode::Cloud => SvgIcon {
                key: "orb-mode-cloud",
                d: CLOUD_BADGE_PATH,
            },
            OrbExecutionMode::Custom => return,
        };
        canvas.save();
        canvas.concat_transform(Transform {
            scale,
            dx: bx - glyph_size / 2.0,
            dy: by - glyph_size / 2.0,
        });
        canvas.stroke_icon(
            &icon,
            self.color8(orb_fg(&self.look), 0.86),
            Stroke::round(2.1),
        );
        canvas.restore();
    }
    fn draw_mic<C: Canvas>(&self, canvas: &mut C, logical: f32, style: OrbStyle) {
        let area = logical * MIC_RATIO;
        let offset = (logical - area) / 2.0;
        let scale = area / 24.0;
        canvas.save();
        canvas.concat_transform(Transform {
            scale,
            dx: offset,
            dy: offset,
        });
        canvas.fill_icon(
            &SvgIcon {
                key: "orb-mic",
                d: MIC_SVG_PATH,
            },
            self.color8(style.icon, style.icon_alpha),
        );
        canvas.restore();
    }
    /// 警告三角形与叹号。
    fn draw_warning<C: Canvas>(&self, canvas: &mut C, area: (f32, f32, f32), style: OrbStyle) {
        self.stroke_polyline(
            canvas,
            area,
            &[(12.0, 3.5), (21.5, 20.0), (2.5, 20.0), (12.0, 3.5)],
            style,
        );
        self.stroke_polyline(canvas, area, &[(12.0, 9.5), (12.0, 14.0)], style);
        canvas.fill_circle(
            lucide(area, 12.0, 17.0),
            1.1 / 24.0 * area.2,
            self.color8(style.icon, style.icon_alpha),
        );
    }
    fn draw_waveform<C: Canvas>(&self, canvas: &mut C, logical: f32, style: OrbStyle) {
        let area = logical
            * if self.hovering {
                WAVE_AREA_RATIO_HOVER
            } else {
                WAVE_AREA_RATIO
            };
        let origin = (logical - area) / 2.0;
        WAVE_BARS.draw(
            canvas,
            self.dpi,
            Point::new(origin, origin),
            area,
            &self.wave_display,
            self.color8(style.icon, style.icon_alpha),
        );
    }
    fn draw_spinner<C: Canvas>(&self, canvas: &mut C, logical: f32, style: OrbStyle) {
        let side = logical * ICON_RATIO;
        let stroke = (1.8 / 24.0 * side).max(1.8);
        let radius = side / 2.0 - stroke / 2.0;
        let center = logical / 2.0;
        let point =
            |angle: f32| Point::new(center + radius * angle.cos(), center + radius * angle.sin());
        let start = self.spinner_angle.to_radians();
        let sweep = 100.0f32.to_radians();
        // 底环按不透明的混合色画：WindowsLegacy 的颜色会再乘一次透明度，底环只有 0.2 的不透明度，
        // 再乘一次在 Windows 上就看不见了。描边与图标沿用与胶囊相同的颜色规则。
        let amount = 0.2 * style.icon_alpha;
        let mix = |bg: u8, fg: u8| {
            (f32::from(bg) + (f32::from(fg) - f32::from(bg)) * amount).round() as u8
        };
        let (bg, _) = orb_bg(&self.look);
        let track = (
            mix(bg.0, style.icon.0),
            mix(bg.1, style.icon.1),
            mix(bg.2, style.icon.2),
        );
        canvas.stroke_circle(
            Point::new(center, center),
            radius,
            self.color8(track, 1.0),
            Stroke::plain(stroke),
        );
        let from = point(start);
        let to = point(start + sweep);
        canvas.stroke_path(
            &[
                SvgSeg::Move(from.x, from.y),
                SvgSeg::Arc {
                    x: to.x,
                    y: to.y,
                    rx: radius,
                    ry: radius,
                    rotation: 0.0,
                    large: false,
                    sweep: true,
                },
            ],
            self.color8(style.icon, style.icon_alpha),
            Stroke::plain(stroke),
        );
    }
    fn stroke_polyline<C: Canvas>(
        &self,
        canvas: &mut C,
        area: (f32, f32, f32),
        points: &[(f32, f32)],
        style: OrbStyle,
    ) {
        let width = 1.8 / 24.0 * area.2;
        for pair in points.windows(2) {
            canvas.line(
                lucide(area, pair[0].0, pair[0].1),
                lucide(area, pair[1].0, pair[1].1),
                self.color8(style.icon, style.icon_alpha),
                Stroke::round(width),
            );
        }
    }
    fn draw_enter_arrow<C: Canvas>(&self, canvas: &mut C, area: (f32, f32, f32), style: OrbStyle) {
        self.stroke_polyline(
            canvas,
            area,
            &[(20.0, 4.0), (20.0, 11.0), (16.0, 15.0), (4.0, 15.0)],
            style,
        );
        self.stroke_polyline(
            canvas,
            area,
            &[(9.0, 10.0), (4.0, 15.0), (9.0, 20.0)],
            style,
        );
    }
    fn draw_clipboard<C: Canvas>(&self, canvas: &mut C, area: (f32, f32, f32), style: OrbStyle) {
        let width = 1.8 / 24.0 * area.2;
        let tl = lucide(area, 4.0, 5.0);
        let br = lucide(area, 20.0, 22.0);
        let radius = 2.0 / 24.0 * area.2;
        let outer = Rect::new(tl.x, tl.y, br.x, br.y);
        let tl = lucide(area, 8.0, 1.5);
        let br = lucide(area, 16.0, 5.5);
        let tab = Rect::new(tl.x, tl.y, br.x, br.y);
        let (bg, _) = orb_bg(&self.look);
        canvas.fill_rounded_rect(tab, radius / 2.0, self.color8(bg, 1.0));
        let color = self.color8(style.icon, style.icon_alpha);
        canvas.stroke_rounded_rect(outer, radius, color, Stroke::plain(width));
        canvas.stroke_rounded_rect(tab, radius / 2.0, color, Stroke::plain(width));
    }
}
fn lucide(area: (f32, f32, f32), x: f32, y: f32) -> Point {
    Point::new(area.0 + x / 24.0 * area.2, area.1 + y / 24.0 * area.2)
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use crate::testing::{Draw, FakeText, RecordingCanvas};
    use std::time::Duration;

    const PHASES: [OrbPhase; 14] = [
        OrbPhase::Idle,
        OrbPhase::Armed,
        OrbPhase::Moving,
        OrbPhase::Positioning,
        OrbPhase::Recording,
        OrbPhase::Processing,
        OrbPhase::SmartProcessing,
        OrbPhase::Success,
        OrbPhase::Fallback,
        OrbPhase::Error,
        OrbPhase::Cancelled,
        OrbPhase::Busy,
        OrbPhase::Submitting,
        OrbPhase::Submitted,
    ];
    fn hit(phase: OrbPhase, dpi: u32) -> OrbHit {
        OrbHit {
            phase,
            dpi,
            transient: false,
            can_submit: false,
        }
    }
    fn down(pointer: &mut OrbPointer, hit: &OrbHit) {
        assert!(pointer
            .event(
                PointerEvent::LeftDown {
                    client: (9, 8),
                    screen: (100, 200)
                },
                hit
            )
            .is_empty());
    }
    fn move_to(
        pointer: &mut OrbPointer,
        hit: &OrbHit,
        screen: (i32, i32),
    ) -> Vec<PointerStep<OrbAction, OrbInput>> {
        pointer.event(
            PointerEvent::Move {
                client: (-50, 700),
                screen,
            },
            hit,
        )
    }
    fn cx(now: Instant, dpi: u32) -> Cx<'static, FakeText> {
        Cx {
            now,
            dpi,
            area: PxRect::default(),
            text: &FakeText,
        }
    }
    fn state(model: &mut Orb, phase: OrbPhase, cx: &Cx<'_, FakeText>) {
        model.apply(
            Command::SetState {
                phase,
                transient: false,
                can_submit: false,
            },
            cx,
        );
    }
    fn settle(model: &mut Orb, now: Instant) {
        let context = cx(now, 96);
        model.apply(Command::Show, &context);
        model.prepare_frame(&context);
        model.on_frame(0.016, &context);
        model.on_frame(0.320, &cx(now + Duration::from_millis(320), 96));
        model.prepare_frame(&cx(now + Duration::from_millis(320), 96));
    }

    #[test]
    fn phases_roundtrip_and_spinner_membership() {
        for phase in PHASES {
            assert_eq!(OrbPhase::from_str(phase.as_str()), Some(phase));
        }
        assert_eq!(OrbPhase::from_str("unknown"), None);
        assert_eq!(
            PHASES
                .into_iter()
                .filter(|p| p.is_spinner())
                .collect::<Vec<_>>(),
            vec![
                OrbPhase::Positioning,
                OrbPhase::Processing,
                OrbPhase::SmartProcessing,
                OrbPhase::Busy,
                OrbPhase::Submitting
            ]
        );
    }
    #[test]
    fn pointer_hover_tracks_once_and_leave_rearms_tracking() {
        let mut pointer = OrbPointer::default();
        let hit = hit(OrbPhase::Idle, 96);
        let enter = vec![
            PointerStep::Op(WindowOp::TrackMouseLeave),
            PointerStep::Model(OrbInput::Hover(true)),
        ];
        assert_eq!(move_to(&mut pointer, &hit, (0, 0)), enter);
        assert!(move_to(&mut pointer, &hit, (1, 1)).is_empty());
        assert_eq!(
            pointer.event(PointerEvent::Leave, &hit),
            vec![PointerStep::Model(OrbInput::Hover(false))]
        );
        assert_eq!(move_to(&mut pointer, &hit, (2, 2)), enter);
    }
    #[test]
    fn pointer_drag_uses_screen_distance_and_dpi_scaled_five_pixel_threshold() {
        for (dpi, below, threshold) in [
            (0, 4, 5),
            (96, 4, 5),
            (120, 6, 7),
            (144, 7, 8),
            (168, 8, 9),
            (192, 9, 10),
        ] {
            let mut pointer = OrbPointer::default();
            let hit = hit(OrbPhase::Idle, dpi);
            move_to(&mut pointer, &hit, (100, 200));
            down(&mut pointer, &hit);
            assert!(
                move_to(&mut pointer, &hit, (100 + below, 200)).is_empty(),
                "dpi={dpi}"
            );
            assert_eq!(
                move_to(&mut pointer, &hit, (100 + threshold, 200)),
                vec![
                    PointerStep::Op(WindowOp::Action(OrbAction::DragStarted)),
                    PointerStep::Op(WindowOp::BeginSystemDrag)
                ],
                "dpi={dpi}"
            );
            assert!(move_to(&mut pointer, &hit, (500, 600)).is_empty());
            assert!(pointer
                .event(PointerEvent::LeftUp { client: (0, 0) }, &hit)
                .is_empty());
        }
        let mut pointer = OrbPointer::default();
        let hit = hit(OrbPhase::Idle, 96);
        down(&mut pointer, &hit);
        let steps = move_to(&mut pointer, &hit, (103, 204));
        assert_eq!(
            steps,
            vec![
                PointerStep::Op(WindowOp::TrackMouseLeave),
                PointerStep::Model(OrbInput::Hover(true)),
                PointerStep::Op(WindowOp::Action(OrbAction::DragStarted)),
                PointerStep::Op(WindowOp::BeginSystemDrag)
            ]
        );
    }
    #[test]
    fn pointer_drag_allows_every_phase_except_automatic_placement() {
        for phase in PHASES {
            // 手势唤出的临时悬浮球也能拖，否则按住拖动会被当成点击。
            let hit = OrbHit {
                transient: true,
                ..hit(phase, 96)
            };
            let mut pointer = OrbPointer::default();
            move_to(&mut pointer, &hit, (0, 0));
            down(&mut pointer, &hit);
            let steps = move_to(&mut pointer, &hit, (500, 500));
            assert_eq!(
                !steps.is_empty(),
                !matches!(phase, OrbPhase::Moving | OrbPhase::Positioning),
                "{phase:?}"
            );
        }
    }
    #[test]
    fn pointer_release_requires_press_and_capture_lost_clears_it() {
        let hit = hit(OrbPhase::Idle, 96);
        let mut pointer = OrbPointer::default();
        assert!(pointer
            .event(PointerEvent::LeftUp { client: (0, 0) }, &hit)
            .is_empty());
        down(&mut pointer, &hit);
        assert!(pointer.event(PointerEvent::CaptureLost, &hit).is_empty());
        assert!(pointer
            .event(PointerEvent::LeftUp { client: (0, 0) }, &hit)
            .is_empty());
        down(&mut pointer, &hit);
        move_to(&mut pointer, &hit, (110, 200));
        pointer.event(PointerEvent::CaptureLost, &hit);
        assert!(pointer
            .event(PointerEvent::LeftUp { client: (0, 0) }, &hit)
            .is_empty());
        assert!(move_to(&mut pointer, &hit, (600, 600)).is_empty());
    }
    #[test]
    fn pointer_clicks_follow_current_phase_without_toggling_click_through() {
        for phase in PHASES {
            for can_submit in [false, true] {
                let hit = OrbHit {
                    can_submit,
                    ..hit(phase, 96)
                };
                let mut pointer = OrbPointer::default();
                down(&mut pointer, &hit);
                // 捕获期间抬起点在球外仍算点击。
                let steps = pointer.event(
                    PointerEvent::LeftUp {
                        client: (-100, -100),
                    },
                    &hit,
                );
                let expected = orb_click_action(phase.as_str(), can_submit)
                    .map(|action| PointerStep::Op(WindowOp::Action(OrbAction::Click(action))))
                    .into_iter()
                    .collect::<Vec<_>>();
                assert_eq!(steps, expected, "{phase:?}/{can_submit}");
                assert!(pointer
                    .event(PointerEvent::LeftUp { client: (0, 0) }, &hit)
                    .is_empty());
            }
        }
        let mut pointer = OrbPointer::default();
        down(&mut pointer, &hit(OrbPhase::Idle, 96));
        assert_eq!(
            pointer.event(
                PointerEvent::LeftUp { client: (0, 0) },
                &hit(OrbPhase::Recording, 96)
            ),
            vec![PointerStep::Op(WindowOp::Action(OrbAction::Click(
                OrbClickAction::Stop
            )))]
        );
        assert_eq!(pointer.cursor(&hit(OrbPhase::Idle, 96)), CursorShape::Hand);
        assert_eq!(pointer.cursor(&hit(OrbPhase::Armed, 96)), CursorShape::Hand);
        assert_eq!(pointer.cursor(&hit(OrbPhase::Submitted, 96)), CursorShape::Hand);
        assert_eq!(pointer.cursor(&hit(OrbPhase::Moving, 96)), CursorShape::Arrow);
    }
    #[test]
    fn pointer_right_click_maps_every_phase_without_requiring_left_press() {
        for phase in PHASES {
            for transient in [false, true] {
                for can_submit in [false, true] {
                    let hit = OrbHit {
                        phase,
                        transient,
                        can_submit,
                        dpi: 96,
                    };
                    let mut pointer = OrbPointer::default();
                    let expected = match phase {
                        OrbPhase::Error => Some(OrbContextAction::DismissError),
                        OrbPhase::Recording | OrbPhase::Processing | OrbPhase::SmartProcessing => {
                            Some(OrbContextAction::Cancel)
                        }
                        OrbPhase::Success if can_submit => Some(OrbContextAction::DismissSubmit),
                        OrbPhase::Submitted
                        | OrbPhase::Success
                        | OrbPhase::Fallback
                        | OrbPhase::Cancelled
                            if transient =>
                        {
                            Some(OrbContextAction::DismissSubmit)
                        }
                        OrbPhase::Armed => Some(OrbContextAction::Menu),
                        OrbPhase::Idle if !transient => Some(OrbContextAction::Menu),
                        _ => None,
                    };
                    assert_eq!(
                        pointer.event(PointerEvent::RightUp { client: (0, 0) }, &hit),
                        expected
                            .into_iter()
                            .map(|a| PointerStep::Op(WindowOp::Action(OrbAction::Context(a))))
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
    #[test]
    fn model_commands_return_ordered_ops_and_move_does_not_redraw() {
        let now = Instant::now();
        let context = cx(now, 96);
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        let bounds = PxRect::new(-400, 50, 81, 81);
        assert_eq!(
            model.apply(
                Command::SetRect {
                    x: bounds.x,
                    y: bounds.y,
                    size: 81
                },
                &context
            ),
            vec![WindowOp::SetBounds(bounds), WindowOp::Redraw]
        );
        assert_eq!(model.rect(), bounds);
        assert_eq!(
            model.apply(Command::MoveTo { x: -800, y: 60 }, &context),
            vec![WindowOp::MoveTo { x: -800, y: 60 }]
        );
        assert_eq!(model.rect(), PxRect::new(-800, 60, 81, 81));
        assert!(model.prepare_frame(&context).is_none());
        assert_eq!(
            model.apply(Command::SetOpacity(0.6), &context),
            vec![WindowOp::Redraw]
        );
        assert_eq!(
            model.apply(Command::Show, &context),
            vec![WindowOp::Redraw, WindowOp::RaiseTopmost]
        );
        assert!(model.is_visible());
        assert_eq!(
            model.apply(Command::SetInteractive(false), &context),
            vec![WindowOp::SetInteractive(false)]
        );
        assert!(model
            .apply(
                Command::SetWaveform {
                    level: 0.3,
                    peaks: vec![0.1]
                },
                &context
            )
            .is_empty());
        assert_eq!(model.prepare_frame(&context).unwrap().alpha, 0.0);
    }
    #[test]
    fn dpi_change_preserves_logical_size_and_uses_suggested_origin() {
        for (old, new, size) in [(96, 144, 65), (144, 120, 97), (168, 96, 113), (0, 192, 1)] {
            let mut model = Orb::new(old, &Look::WINDOWS_LEGACY);
            let context = cx(Instant::now(), new);
            model.apply(Command::SetRect { x: 30, y: 40, size }, &context);
            let expected = ((f64::from(size) * 96.0 / f64::from(old.max(1))) * f64::from(new)
                / 96.0)
                .round()
                .max(1.0) as i32;
            let bounds = PxRect::new(-1300, -200, expected, expected);
            assert_eq!(
                model.window_event(
                    WindowEvent::DpiChanged {
                        dpi: new,
                        suggested: PxRect::new(-1300, -200, 999, 888)
                    },
                    &context
                ),
                vec![WindowOp::SetBounds(bounds), WindowOp::Redraw]
            );
            assert_eq!(model.rect(), bounds);
            assert!(model
                .window_event(
                    WindowEvent::DpiChanged {
                        dpi: new,
                        suggested: PxRect::default()
                    },
                    &context
                )
                .is_empty());
            assert!(model
                .window_event(
                    WindowEvent::DpiChanged {
                        dpi: 0,
                        suggested: PxRect::default()
                    },
                    &context
                )
                .is_empty());
        }
    }
    #[test]
    fn moved_and_system_drag_end_update_rect_before_drag_finished() {
        static MIRRORS: OrbMirrors = OrbMirrors::new();
        MIRRORS.set_rect(0, 0, 64);
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY).with_mirrors(&MIRRORS);
        let context = cx(Instant::now(), 96);
        assert!(model
            .window_event(WindowEvent::Moved { x: -80, y: -20 }, &context)
            .is_empty());
        assert_eq!(model.rect(), PxRect::new(-80, -20, 64, 64));
        assert_eq!(MIRRORS.rect(), Some((-80, -20, 64)));
        let bounds = PxRect::new(-90, 200, 96, 96);
        assert_eq!(
            model.window_event(WindowEvent::SystemDragEnded { bounds }, &context),
            vec![WindowOp::Action(OrbAction::DragFinished)]
        );
        assert_eq!(model.rect(), bounds);
        assert_eq!(MIRRORS.rect(), Some((-90, 200, 96)));
    }
    #[test]
    fn hidden_phase_and_positioning_defer_style_target_until_visible_prepare() {
        let now = Instant::now();
        let look = Look::WINDOWS_LEGACY;
        let mut model = Orb::new(96, &look);
        let context = cx(now, 96);
        state(&mut model, OrbPhase::Error, &context);
        assert!(model.style_target == phase_style(OrbPhase::Idle, false, &look));
        assert!(model.prepare_frame(&context).is_none());
        model.apply(Command::Show, &context);
        assert_eq!(model.style_blend_start, None);
        model.prepare_frame(&context);
        assert!(model.style_target == phase_style(OrbPhase::Error, false, &look));
        assert_eq!(model.style_blend_start, Some(now));
        assert!(model.blended_style(now) == phase_style(OrbPhase::Idle, false, &look));
        let later = now + Duration::from_secs(1);
        state(&mut model, OrbPhase::Positioning, &cx(later, 96));
        model.prepare_frame(&cx(later, 96));
        assert!(model.style_target == phase_style(OrbPhase::Error, false, &look));
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, later);
        assert!(canvas.calls.is_empty());
    }
    #[test]
    fn hide_show_before_first_exit_frame_stays_visible_and_exit_finishes_once() {
        let now = Instant::now();
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        assert_eq!(
            model.apply(Command::Hide, &cx(now, 96)),
            vec![WindowOp::Hide]
        );
        settle(&mut model, now);
        let later = now + Duration::from_secs(1);
        assert_eq!(
            model.apply(Command::Hide, &cx(later, 96)),
            vec![WindowOp::SetInteractive(false)]
        );
        assert!(!model.is_visible());
        model.apply(Command::Show, &cx(later, 96));
        model.on_frame(0.016, &cx(later, 96));
        assert_eq!(model.prepare_frame(&cx(later, 96)).unwrap().alpha, 1.0);
        assert!(!<Orb as OverlayModel<FakeText>>::wants_frames(
            &model, later
        ));
        model.apply(Command::Hide, &cx(later, 96));
        model.on_frame(0.016, &cx(later, 96));
        assert_eq!(
            model.on_frame(0.140, &cx(later + Duration::from_millis(140), 96)),
            vec![WindowOp::Hide, WindowOp::Redraw]
        );
        assert!(model.prepare_frame(&cx(later, 96)).is_none());
        assert!(!<Orb as OverlayModel<FakeText>>::wants_frames(
            &model, later
        ));
    }
    #[test]
    fn spinner_advances_six_degrees_per_frame_in_every_phase_not_per_dt() {
        let now = Instant::now();
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        for (index, phase) in PHASES.into_iter().enumerate() {
            state(&mut model, phase, &cx(now, 96));
            model.on_frame(if index % 2 == 0 { 0.001 } else { 10.0 }, &cx(now, 96));
            assert_eq!(model.spinner_angle, (index + 1) as f32 * 6.0);
        }
        model.spinner_angle = 354.0;
        model.on_frame(0.0, &cx(now, 96));
        assert_eq!(model.spinner_angle, 0.0);
    }
    #[test]
    fn recording_wave_smoothing_uses_first_frame_delta_and_hover_redraws() {
        let now = Instant::now();
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        state(&mut model, OrbPhase::Recording, &cx(now, 96));
        model.apply(Command::Show, &cx(now, 96));
        model.apply(
            Command::SetWaveform {
                level: 1.0,
                peaks: vec![],
            },
            &cx(now, 96),
        );
        model.on_frame(FIRST_FRAME_DT, &cx(now, 96));
        let expected = 1.0 - (-FIRST_FRAME_DT / WAVE_SMOOTH_S).exp();
        assert_eq!(model.wave_display, [expected; 5]);
        assert_eq!(
            model.input(OrbInput::Hover(true), &cx(now, 96)),
            vec![WindowOp::Redraw]
        );
        assert!(model.hovering());
        assert!(<Orb as OverlayModel<FakeText>>::wants_frames(&model, now));
    }
    #[test]
    fn draw_uses_the_panel_face_mic_transform_line_icons_and_clipboard_fill_first() {
        let now = Instant::now();
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        settle(&mut model, now);
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, now);
        let (expected_bg, expected_bg_alpha) = orb_bg(&Look::WINDOWS_LEGACY);
        let idle_style = phase_style(OrbPhase::Idle, false, &Look::WINDOWS_LEGACY);
        assert!(
            matches!(canvas.calls[0],Draw::FillCircle(_,_,color) if color==model.color8(expected_bg, expected_bg_alpha))
        );
        assert!(
            matches!(canvas.calls[1],Draw::StrokeCircle(_,_,color,_) if color==model.color8(idle_style.border, idle_style.border_alpha))
        );
        assert!(matches!(canvas.calls[2], Draw::Save));
        assert!(matches!(canvas.calls[3], Draw::Transform(_)));
        assert!(matches!(canvas.calls[4], Draw::Icon("orb-mic", _, None)));
        assert!(matches!(canvas.calls[5], Draw::Restore));
        // 完成和出错用线条图标，两个平台都不依赖符号字体。
        for phase in [OrbPhase::Success, OrbPhase::Error] {
            state(&mut model, phase, &cx(now, 96));
            model.prepare_frame(&cx(now, 96));
            canvas.calls.clear();
            model.draw(&mut canvas, now);
            assert!(matches!(canvas.calls[2], Draw::Line(..)));
            assert!(!canvas.calls.iter().any(|call| matches!(call, Draw::Text(..))));
            // 出错的警告三角末尾多一个叹号的点；完成的对勾只有线段。
            let dot = matches!(canvas.calls.last(), Some(Draw::FillCircle(..)));
            assert_eq!(dot, phase == OrbPhase::Error);
        }
        state(&mut model, OrbPhase::Fallback, &cx(now, 96));
        model.prepare_frame(&cx(now, 96));
        canvas.calls.clear();
        model.draw(&mut canvas, now);
        assert!(matches!(canvas.calls[2], Draw::FillRounded(_, _, _)));
        assert!(matches!(canvas.calls[3], Draw::StrokeRounded(_, _, _, _)));
        assert!(matches!(canvas.calls[4], Draw::StrokeRounded(_, _, _, _)));
    }

    #[test]
    fn expired_hover_transition_keeps_frames_until_final_color_is_drawn() {
        let now = Instant::now();
        let mut model = Orb::new(96, &Look::WINDOWS_LEGACY);
        settle(&mut model, now);
        let start = now + Duration::from_secs(1);
        let mut pointer = OrbPointer::default();
        let steps = pointer.event(
            PointerEvent::Move {
                client: (32, 32),
                screen: (32, 32),
            },
            &<Orb as OverlayModel<FakeText>>::hit(&model),
        );
        for step in steps {
            if let PointerStep::Model(input) = step {
                model.input(input, &cx(start, 96));
            }
        }
        model.prepare_frame(&cx(start, 96));
        let mut clock = FrameClock::new();
        assert_eq!(
            clock.sync(<Orb as OverlayModel<FakeText>>::wants_frames(&model, start)),
            Some(true)
        );
        let middle = start + Duration::from_millis(75);
        model.on_frame(0.075, &cx(middle, 96));
        model.prepare_frame(&cx(middle, 96));
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, middle);
        let hover_style = phase_style(OrbPhase::Idle, true, &Look::WINDOWS_LEGACY);
        assert!(
            matches!(canvas.calls[1],Draw::StrokeCircle(_,_,color,_) if color!=model.color8(hover_style.border, hover_style.border_alpha))
        );
        let end = start + Duration::from_millis(151);
        // 已悬停的 Move 没有模型输入，宿主仍会查询 wants_frames 来同步定时器。
        assert!(pointer
            .event(
                PointerEvent::Move {
                    client: (33, 32),
                    screen: (33, 32)
                },
                &<Orb as OverlayModel<FakeText>>::hit(&model)
            )
            .is_empty());
        assert_eq!(
            clock.sync(<Orb as OverlayModel<FakeText>>::wants_frames(&model, end)),
            None
        );
        assert!(clock.is_active());
        assert_eq!(model.on_frame(0.076, &cx(end, 96)), vec![WindowOp::Redraw]);
        model.prepare_frame(&cx(end, 96));
        canvas.calls.clear();
        model.draw(&mut canvas, end);
        assert!(
            matches!(canvas.calls[1],Draw::StrokeCircle(_,_,color,_) if color==model.color8(hover_style.border, hover_style.border_alpha))
        );
        assert_eq!(model.style_blend_start, None);
        assert_eq!(
            clock.sync(<Orb as OverlayModel<FakeText>>::wants_frames(&model, end)),
            Some(false)
        );
    }
}
