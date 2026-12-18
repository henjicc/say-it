//! 智能助手回答窗：轻盈半透明悬浮卡片，贴着选区或指针出现，高度随内容伸缩，
//! 超过上限后正文滚动。遵循无多余分割线、图标优先与悬停提示的设计：
//! 顶部仅保留状态点、短标题、上下文小图标与挂起/置顶/关闭三枚纯图标；
//! 正文区展示步骤进度（完成后自动收起）、可选中的 Markdown 回答、纯图标动作栏与引用芯片；
//! 底部为柔和底色输入胶囊，支持运行中随时插话补充与看屏/联网切换。
use crate::anim::{approach, ease_in_out_cubic, ease_out_cubic, Transition};
use crate::canvas::{
    Canvas, FontFamily, ParagraphAlign, SvgIcon, TextAlign, TextEngine, TextStyle, TextTint,
    UniformLineSpacing,
};
use crate::geom::{Color, Point, PxRect, Rect, Shape, Stroke, Transform};
use crate::indicator::wave_scale;
use crate::look::{Look, Tone};
use crate::orb;
use crate::ui::gesture::ClickCounter;
use crate::ui::rich_text::{RichText, RichTheme};
use crate::ui::scroll::Scroll;
use crate::ui::text_field::{FieldColors, FieldEvent, TextField};
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::*;
use std::time::{Duration, Instant};

const WIDTH: f32 = 520.0;
/// 唤醒态 1:1 复刻悬浮球规格（52×52 圆球，居中 5 柱菱形声纹）。
const CAPSULE_ORB_SIZE: f32 = 52.0;
const CAPSULE_ORB_RADIUS: f32 = 26.0;
const CAPSULE_MAX_WIDTH: f32 = 326.0;
const CAPSULE_MAX_HEIGHT: f32 = 116.0;
const CAPSULE_THINK_HEIGHT: f32 = DOCK_PILL_HEIGHT;
const CAPSULE_THINK_RADIUS: f32 = DOCK_PILL_RADIUS;
const CAPSULE_WRAP_RADIUS: f32 = 18.0;
const CAPSULE_PAD_X: f32 = 16.0;
const CAPSULE_PAD_Y: f32 = 14.0;
const CAPSULE_STAGE_WIDTH: f32 = CAPSULE_MAX_WIDTH + CAPSULE_PAD_X * 2.0;
const CAPSULE_STAGE_HEIGHT: f32 = CAPSULE_MAX_HEIGHT + CAPSULE_PAD_Y * 2.0;
const CAPSULE_CURSOR_OFFSET: f32 = 14.0;
const CAPSULE_MORPH_MS: f32 = 380.0;
const CAPSULE_STATUS_MS: f32 = 260.0;
const CAPSULE_OUTGOING_MS: f32 = 180.0;
const CAPSULE_TEXT_FADE_MS: f32 = 200.0;
const CAPSULE_WAVE_SMOOTH_S: f32 = 0.070;
const CAPSULE_THINK_LABEL: &str = "深度思考中…";
const MORPH_MS: f32 = 420.0;
const FOLD_MORPH_MS: f32 = 380.0;
const DOCK_PILL_WIDTH: f32 = crate::assistant_dock::PILL_WIDTH;
const DOCK_PILL_HEIGHT: f32 = 38.0;
const DOCK_PILL_RADIUS: f32 = 19.0;
const MIN_HEIGHT: f32 = 148.0;
const MAX_HEIGHT: f32 = 560.0;
const HISTORY_MIN_HEIGHT: f32 = 300.0;
const HISTORY_MAX_HEIGHT: f32 = 460.0;
const HISTORY_ROW_H: f32 = 58.0;
const HISTORY_ROW_GAP: f32 = 4.0;
const RADIUS: f32 = 12.0;
const HEADER: f32 = 44.0;
const PAD_X: f32 = 16.0;
const BUTTON: f32 = 28.0;
const SMALL_BTN: f32 = 26.0;
const ICON: f32 = 15.0;
const COMPOSER_PAD: f32 = 12.0;
const FIELD_PAD_X: f32 = 10.0;
const FIELD_PAD_Y: f32 = 9.0;
const FIELD_LINES: u32 = 4;
const STRIP_HEIGHT: f32 = 92.0;
const ROW: f32 = 28.0;
const STEP_ROW: f32 = 20.0;
const GAP: f32 = 10.0;
/// 窗口放不下需要挪开时，离工作区边缘的距离（DIP）。
const EDGE: f32 = 12.0;
const APPEAR_SLIDE_DIP: f32 = 14.0;
const DOCK_ENTER_SLIDE_DIP: f32 = 28.0;
const DISMISS_SLIDE_DIP: f32 = 10.0;
const WAVE_BARS: usize = 19;
const MAX_CITATIONS: usize = 3;
const MAX_HISTORY_VISIBLE_HITS: usize = 20;
const COPIED_FEEDBACK_MS: u64 = 1800;
pub const MAX_PROMPT_CHARS: usize = 8000;

const ID_DRAG: u16 = 0;
const ID_PIN: u16 = 1;
const ID_CLOSE: u16 = 2;
const ID_BODY: u16 = 3;
const ID_EARLIER: u16 = 4;
const ID_REASONING: u16 = 5;
const ID_REGENERATE: u16 = 6;
const ID_COPY: u16 = 7;
const ID_INSERT: u16 = 8;
const ID_FIELD: u16 = 9;
const ID_SEND: u16 = 10;
const ID_STRIP: u16 = 11;
const ID_FOLD: u16 = 12;
const ID_STEPS: u16 = 13;
const ID_TTS: u16 = 14;
const ID_TOGGLE_SCREEN: u16 = 15;
const ID_TOGGLE_WEB: u16 = 16;
const ID_MIC: u16 = 17;
const ID_HISTORY: u16 = 18;
const ID_HISTORY_BACK: u16 = 19;
const ID_HISTORY_NEW: u16 = 20;
const PERM_BAR_H: f32 = 44.0;
const PERM_BAR_GAP: f32 = 8.0;
const PERM_BTN_W: f32 = 54.0;
const PERM_BTN_H: f32 = 26.0;
const ID_CAPSULE: u16 = 21;
const ID_PERM_ALLOW: u16 = 22;
const ID_PERM_DENY: u16 = 23;
const ID_CITATION_BASE: u16 = 40;
const ID_HISTORY_ITEM_BASE: u16 = 100;

// Lucide 图标，24×24 视框。
const PIN_ICON: SvgIcon = SvgIcon {
    key: "answer-pin",
    d: "M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z",
};
const FOLD_ICON: SvgIcon = SvgIcon {
    key: "answer-fold",
    d: "M19 5v14M5 12h10M11 8l4 4-4 4",
};
const CLOSE_ICON: SvgIcon = SvgIcon {
    key: "answer-close",
    d: "M18 6L6 18M6 6l12 12",
};
const COPY_ICON: SvgIcon = SvgIcon {
    key: "answer-copy",
    d: "M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2zM4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2",
};
const CHECK_ICON: SvgIcon = SvgIcon {
    key: "answer-check",
    d: "M20 6L9 17l-5-5",
};
const REGENERATE_ICON: SvgIcon = SvgIcon {
    key: "answer-regenerate",
    d: "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5",
};
const MIC_ICON: SvgIcon = SvgIcon {
    key: "answer-mic",
    d: "M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3M19 10v2a7 7 0 0 1-14 0v-2M12 19v3",
};
const SEND_ICON: SvgIcon = SvgIcon {
    key: "answer-send",
    d: "M5 12l7-7 7 7M12 19V5",
};
const CHEVRON_RIGHT: SvgIcon = SvgIcon {
    key: "answer-chevron-right",
    d: "M9 18l6-6-6-6",
};
const CHEVRON_DOWN: SvgIcon = SvgIcon {
    key: "answer-chevron-down",
    d: "M6 9l6 6 6-6",
};
const INSERT_ICON: SvgIcon = SvgIcon {
    key: "answer-insert",
    d: "M20 4v7a4 4 0 0 1-4 4H4M9 10l-5 5 5 5",
};
const VOLUME_ICON: SvgIcon = SvgIcon {
    key: "answer-volume",
    d: "M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14",
};
const STOP_ICON: SvgIcon = SvgIcon {
    key: "answer-stop",
    d: "M6 6h12v12H6z",
};
const SCREEN_ICON: SvgIcon = SvgIcon {
    key: "answer-screen",
    d: "M3 5h18a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM8 21h8M12 17v4",
};
const GLOBE_ICON: SvgIcon = SvgIcon {
    key: "answer-globe",
    d: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zM2 12h20M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z",
};
const HISTORY_ICON: SvgIcon = SvgIcon {
    key: "answer-history",
    d: "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M12 7v5l3 2",
};
const BACK_ICON: SvgIcon = SvgIcon {
    key: "answer-back",
    d: "M19 12H5M12 19l-7-7 7-7",
};
const PLUS_ICON: SvgIcon = SvgIcon {
    key: "answer-plus",
    d: "M12 5v14M5 12h14",
};

/// 弹窗内历史列表的一条记录摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryItem {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub time_label: String,
}

/// 窗口入场 / 退场方向：普通出现、从右侧气泡展开/挂起、从左侧气泡展开/挂起。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionKind {
    #[default]
    Appear,
    RightDock,
    LeftDock,
}

/// 智能助手鼠标跟随胶囊所处阶段：聆听录音波形 / 思考检索处理中。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapsulePhase {
    Listening,
    Thinking,
}

/// 智能助手胶囊唤醒锚点：跟随鼠标（左缘锚定向右展开）或从停靠栏 `+` 原位变身（贴边防撞）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CapsuleAnchor {
    #[default]
    CursorLeft,
    DockAdd {
        add_rect: PxRect,
        grow_left: bool,
    },
}

/// 之前的一轮问答。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepState {
    #[default]
    Done,
    Active,
    Pending,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnswerStep {
    pub label: String,
    pub state: StepState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Citation {
    pub title: String,
    pub host: String,
    pub url: String,
}

/// ACP 本地 Agent 执行敏感工具前请求用户行内确认。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionPrompt {
    pub request_id: String,
    pub title: String,
    pub detail: String,
}

/// 后端给的回答快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnswerView {
    pub session_id: String,
    /// 左上角的任务名或会话短标题。
    pub label: String,
    /// 本轮之前的问答，最早的在前。
    pub earlier: Vec<Turn>,
    /// 本轮的问题原文。
    pub question: Option<String>,
    pub text: String,
    pub reasoning: String,
    pub error: Option<String>,
    pub streaming: bool,
    pub can_insert: bool,
    pub pinned: bool,
    /// 能否继续追问或中途插话（问答类回答才有对话上下文）；不能时不显示输入框。
    pub can_follow_up: bool,
    /// 追问快捷键的显示名；None = 未设置，输入框不提示按键。
    pub hotkey: Option<String>,
    /// 执行步骤进度（看屏截图、联网检索、融入补充等）。
    pub steps: Vec<AnswerStep>,
    /// 回答中提取的可点击网页来源芯片。
    pub citations: Vec<Citation>,
    /// 当前会话是否附带看屏视觉 / 是否启用联网检索。
    pub has_screen: bool,
    pub has_web: bool,
    /// 当前模型是否具备视觉 / 联网 / TTS 朗读能力。
    pub vision_supported: bool,
    pub web_supported: bool,
    pub tts_supported: bool,
    pub tts_playing: bool,
    /// 是否允许挂起折叠为右侧桌面气泡（智能助手会话为 true）。
    pub can_fold: bool,
    /// 通过 `+` 新建的空白提问卡片。
    pub is_blank: bool,
    /// ACP 本地 Agent 正在等待用户确认的操作请求；为 `None` 时不占用布局空间。
    pub pending_permission: Option<PermissionPrompt>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// 显示新回答。pointer 为期望位置，work 为所在屏的工作区（DesktopPx）；
    /// focus 时取得键盘焦点；motion 控制入场方向；dock_rect 为来源挂起气泡的精确屏幕矩形；
    /// open_history 为 true 时直接切到历史记录列表。
    Show {
        view: AnswerView,
        pointer: (i32, i32),
        work: PxRect,
        focus: bool,
        motion: MotionKind,
        dock_rect: Option<PxRect>,
        open_history: bool,
    },
    /// 同一回答的更新（流式输出、置顶变化、出错、步骤/播报变化）。
    Update(AnswerView),
    /// 弹窗内历史记录列表数据。
    SetHistory(Vec<HistoryItem>),
    /// 在鼠标位置附近或停靠栏 `+` 原位弹出智能助手紧凑胶囊（聆听 / 思考），随后由 `Show` 原地形变为完整卡片。
    ShowCapsule {
        phase: CapsulePhase,
        text: String,
        pointer: (i32, i32),
        work: PxRect,
        anchor: CapsuleAnchor,
    },
    /// 更新智能助手胶囊的阶段或实时转写/步骤提示文案。
    UpdateCapsule {
        phase: CapsulePhase,
        text: String,
    },
    /// 语音追问开始、结束与实时识别的文字；hotkey 表示是按住快捷键开始的。
    Voice {
        active: bool,
        text: String,
        hotkey: bool,
    },
    /// 语音追问的音量（RMS，0..1）。
    Level(f32),
    /// 剪贴板文字，回应 `AnswerAction::Paste`。
    Paste(String),
    /// 追问没发出去时把草稿放回输入框。
    RestoreDraft(String),
    /// 挂起折叠：将当前回答卡片物理形变并飞入目标挂起气泡的精确屏幕矩形，落位后发出 `FoldLanded`。
    FoldTo {
        target: PxRect,
        motion: MotionKind,
    },
    Hide(MotionKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerAction {
    Close,
    Fold,
    /// 挂起折叠飞行已精确落位到目标停靠气泡，通知后端在同像素瞬间显形停靠气泡。
    FoldLanded,
    /// 从停靠气泡展开的首帧 GPU 画面已提交覆盖原气泡，通知后端安全移出停靠栏对应气泡，避免 1 帧空窗闪烁。
    ExpandTakenOver,
    /// 从停靠栏 `+` 原位变身为语音悬浮球的首帧已覆盖 `+`，通知停靠栏隐藏 `+` 避免重影。
    CapsuleTakenOver,
    SetPinned(bool),
    /// 写入剪贴板。
    Copy(String),
    Regenerate,
    Insert,
    Send(String),
    StartVoice,
    /// 结束语音并发送。
    StopVoice,
    /// 放弃这次语音追问。
    CancelVoice,
    OpenLink(String),
    /// 请求剪贴板文字，结果用 `Command::Paste` 送回。
    Paste,
    /// 键盘焦点得失；后端据此决定失焦折叠/关闭和快捷键是否用于追问。
    Focused(bool),
    ToggleScreen,
    ToggleWeb,
    ToggleTts,
    /// 打开弹窗内历史记录列表（请求后端拉取智能助手历史）。
    OpenHistory,
    /// 点击某条历史记录，恢复为可继续阅读/追问的会话。
    SelectHistory(String),
    /// 在历史视图中点击新建空白对话。
    NewSession,
    /// 点击思考中的智能助手胶囊，提前展开为完整回答卡片。
    ExpandCapsule,
    /// 用户手动拖动了回答卡片或思考胶囊，上报视觉屏幕矩形与所在屏工作区，供首次折叠贴边吸附对齐。
    Dragged { bounds: PxRect, work: PxRect },
    /// 用户在行内审批条点击「允许」或「拒绝」。
    RespondPermission {
        request_id: String,
        allow: bool,
    },
}

/// 正文里的一个可点区域与它所在的内容坐标。
#[derive(Clone, Copy, Default)]
struct ContentRect {
    rect: Rect,
    shown: bool,
}

struct HistoryItemLayout<L> {
    time_w: f32,
    time: Option<L>,
    title: Option<L>,
    preview: Option<L>,
}

/// 正文在内容坐标中的排布（相对正文左上角，滚动前）。
struct Content<L> {
    earlier_row: ContentRect,
    /// 展开后每轮：问题（矩形 + 排版）、回答顶边。
    earlier: Vec<(Rect, Option<L>, f32)>,
    question: Option<(Rect, Option<L>)>,
    steps_summary: ContentRect,
    steps_top: Option<f32>,
    steps_count: usize,
    step_layouts: Vec<Option<L>>,
    reasoning_row: ContentRect,
    reasoning_text: Option<(L, f32)>,
    answer_top: f32,
    status: Option<(L, f32, bool)>,
    tts: ContentRect,
    regenerate: ContentRect,
    copy: ContentRect,
    insert: ContentRect,
    citations: Vec<(ContentRect, String, Option<L>, String)>,
    height: f32,
}

impl<L> Default for Content<L> {
    fn default() -> Self {
        Self {
            earlier_row: ContentRect::default(),
            earlier: Vec::new(),
            question: None,
            steps_summary: ContentRect::default(),
            steps_top: None,
            steps_count: 0,
            step_layouts: Vec::new(),
            reasoning_row: ContentRect::default(),
            reasoning_text: None,
            answer_top: 0.0,
            status: None,
            tts: ContentRect::default(),
            regenerate: ContentRect::default(),
            copy: ContentRect::default(),
            insert: ContentRect::default(),
            citations: Vec::new(),
            height: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    Body,
    Field,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CapsuleGeom {
    w: f32,
    h: f32,
    r: f32,
}

impl CapsuleGeom {
    const ORB: Self = Self {
        w: CAPSULE_ORB_SIZE,
        h: CAPSULE_ORB_SIZE,
        r: CAPSULE_ORB_RADIUS,
    };
}

#[derive(Clone, Debug)]
enum FlightKind {
    /// 鼠标跟随胶囊 → 完整回答卡片（单画布原地舒展）
    CapsuleToCard {
        from_phase: CapsulePhase,
        from_text: String,
    },
    /// 停靠栏具体某条气泡 → 完整回答卡片（1:1 像素起点飞入舒展）
    DockToCard {
        bubble_title: String,
        bubble_streaming: bool,
        bubble_error: bool,
    },
    /// 完整回答卡片 → 停靠栏目标气泡槽位（1:1 像素落点收缩飞入）
    CardToDock {
        bubble_title: String,
        bubble_streaming: bool,
        bubble_error: bool,
    },
}

#[derive(Clone, Debug)]
struct FlightMorph {
    kind: FlightKind,
    /// 飞行全程锁定的透明 GPU 舞台（DesktopPx），避免中途重建 DXGI SwapChain 导致掉帧。
    stage_px: PxRect,
    from_rect: Rect,
    from_radius: f32,
    to_rect: Rect,
    to_radius: f32,
    progress: f32,
    duration_ms: f32,
    taken_over_sent: bool,
}

impl FlightMorph {
    fn is_fold(&self) -> bool {
        matches!(self.kind, FlightKind::CardToDock { .. })
    }

    fn current_rect(&self) -> (Rect, f32) {
        let m = ease_in_out_cubic(self.progress.clamp(0.0, 1.0));
        let lerp = |a: f32, b: f32| a + (b - a) * m;
        (
            Rect::new(
                lerp(self.from_rect.left, self.to_rect.left),
                lerp(self.from_rect.top, self.to_rect.top),
                lerp(self.from_rect.right, self.to_rect.right),
                lerp(self.from_rect.bottom, self.to_rect.bottom),
            ),
            lerp(self.from_radius, self.to_radius),
        )
    }

    fn current_screen_rect(&self, scale: f32) -> PxRect {
        let (r, _) = self.current_rect();
        let x = self.stage_px.x + (r.left * scale).round() as i32;
        let y = self.stage_px.y + (r.top * scale).round() as i32;
        let w = (r.width() * scale).round().max(1.0) as i32;
        let h = (r.height() * scale).round().max(1.0) as i32;
        PxRect::new(x, y, w, h)
    }
}

fn compute_flight_stage(
    from_px: PxRect,
    to_px: PxRect,
    extra_px: Option<PxRect>,
    scale: f32,
) -> (PxRect, Rect, Rect) {
    let pad_x = (CAPSULE_PAD_X * scale).round() as i32;
    let pad_y = (CAPSULE_PAD_Y * scale).round() as i32;
    let mut left = from_px.x.min(to_px.x);
    let mut top = from_px.y.min(to_px.y);
    let mut right = from_px.right().max(to_px.right());
    let mut bottom = from_px.bottom().max(to_px.bottom());
    if let Some(extra) = extra_px {
        left = left.min(extra.x);
        top = top.min(extra.y);
        right = right.max(extra.right());
        bottom = bottom.max(extra.bottom());
    }
    left -= pad_x;
    top -= pad_y;
    right += pad_x;
    bottom += pad_y;
    let stage = PxRect::new(left, top, (right - left).max(1), (bottom - top).max(1));
    let to_local = |r: PxRect| {
        Rect::new(
            (r.x - stage.x) as f32 / scale,
            (r.y - stage.y) as f32 / scale,
            (r.right() - stage.x) as f32 / scale,
            (r.bottom() - stage.y) as f32 / scale,
        )
    };
    (stage, to_local(from_px), to_local(to_px))
}

fn common_utf16_prefix_len(a: &str, b: &str) -> u32 {
    let mut len = 0u32;
    for (ca, cb) in a.chars().zip(b.chars()) {
        if ca != cb {
            break;
        }
        len += ca.len_utf16() as u32;
    }
    len
}

pub struct Answer<L> {
    look: Look,
    dpi: u32,
    visible: bool,
    transition: Transition,
    exiting: bool,
    enter_motion: MotionKind,
    exit_motion: MotionKind,
    /// 鼠标跟随语音胶囊模式；非 `None` 时显示悬浮球/语泡/状态胶囊，收到 `Show` 时原地形变为完整卡片。
    capsule: Option<(CapsulePhase, String)>,
    capsule_from: CapsuleGeom,
    capsule_target: CapsuleGeom,
    capsule_t: f32,
    capsule_status_t: f32,
    /// 为 true 时胶囊右缘锚定并向左延展（停靠栏贴右时点 `+` 变身，避免撞右边界）。
    capsule_grow_left: bool,
    /// 从停靠栏 `+`（34×34）原位变身为 52×52 悬浮球的图标交接进度（0.0 = `+`，1.0 = 5 柱声纹）。
    capsule_plus_fade: f32,
    /// 停靠栏 `+` 变身首帧是否已通知停靠栏隐藏原 `+` 按钮。
    capsule_taken_over_sent: bool,
    /// 胶囊阶段切换（如聆听 → 思考）时的旧内容交叉淡出快照：(phase, text, progress 0..1)。
    capsule_outgoing: Option<(CapsulePhase, String, f32)>,
    /// 聆听实时转写末尾新字软淡入：(已有前缀 UTF-16 长度, 追加时刻)。
    capsule_fresh: Option<(u32, Instant)>,
    /// 多行聆听文本的平滑底部跟随滚动偏移。
    capsule_text_scroll: f32,
    /// 缓存多行聆听文本的排版与测量高度，避免 60fps 下 on_frame 与 draw 重复排版。
    capsule_wrap_layout: Option<(String, i32, L, f32)>,
    /// 与悬浮球一致的 5 柱菱形声纹平滑显示值。
    orb_wave_display: [f32; 5],
    /// 跨形态物理飞行形变（胶囊↔卡片 / 停靠气泡↔卡片），单画布像素级对齐。
    flight: Option<FlightMorph>,
    view: AnswerView,
    last_text_len: usize,
    rich: RichText<L>,
    earlier_rich: Vec<RichText<L>>,
    /// 当前正在交互/选中的富文本段：`None` 为本轮回答，`Some(i)` 为第 `i` 轮前序回答。
    active_rich_turn: Option<usize>,
    field: TextField<L>,
    draft_session: String,
    switch_draft: Option<fn(&str, &str, &str)>,
    voice_as_draft: bool,
    scroll: Scroll,
    /// 流式输出期间是否跟随底部；用户向上滚动后立即解除，滚回最底才重新开启。
    follow_bottom: bool,
    history_scroll: Scroll,
    history_open: bool,
    history_items: Vec<HistoryItem>,
    history_layouts: Vec<HistoryItemLayout<L>>,
    history_loading: bool,
    header_title_layout: Option<(String, i32, L, f32)>,
    content: Content<L>,
    /// 目标窗口高度与当前动画插值高度（DIP）。
    height: f32,
    display_height: f32,
    body: Rect,
    perm_bar: Rect,
    composer: Rect,
    field_text: Rect,
    /// 希望的窗口左上角（DesktopPx）：出现时是锚点位置，拖动后是拖到的位置。
    x: i32,
    y: i32,
    work: PxRect,
    earlier_open: bool,
    steps_open: bool,
    reasoning_open: bool,
    voice: Option<(String, bool)>,
    levels: [f32; WAVE_BARS],
    focused: bool,
    area: Area,
    clicks: ClickCounter,
    hover: Option<u16>,
    pressed: Option<u16>,
    copied: bool,
    copied_at: Option<Instant>,
    ime_caret: Option<Rect>,
    epoch: Instant,
    locale_dirty: bool,
}

fn style(size: f32, line: f32, weight: u16) -> TextStyle<'static> {
    TextStyle {
        family: FontFamily::SystemUi,
        size,
        weight,
        align: TextAlign::Leading,
        paragraph: ParagraphAlign::Near,
        wrap: true,
        line_spacing: Some(UniformLineSpacing {
            height: line,
            baseline: line * 0.8,
        }),
    }
}
const BODY_SIZE: f32 = 14.0;
const BODY_LINE: f32 = 23.0;
const SMALL_SIZE: f32 = 13.0;
const SMALL_LINE: f32 = 20.0;
const CAPTION_SIZE: f32 = 12.0;
const CAPTION_LINE: f32 = 18.0;

/// 随主窗口色调切换的实底不透明回答窗配色。
struct Palette {
    panel: (f32, f32, f32),
    panel_alpha: f32,
    border: (f32, f32, f32),
    border_alpha: f32,
    line: (f32, f32, f32),
    line_alpha: f32,
    header_fill: (f32, f32, f32),
    header_fill_alpha: f32,
    backdrop: (f32, f32, f32),
    fg: (f32, f32, f32),
    muted: (f32, f32, f32),
    subtle: (f32, f32, f32),
    faint: (f32, f32, f32),
    surface: (f32, f32, f32),
    surface_alpha: f32,
    well: (f32, f32, f32),
    well_alpha: f32,
    accent: (f32, f32, f32),
    accent_text: (f32, f32, f32),
    green: (f32, f32, f32),
    err: (f32, f32, f32),
    white: (f32, f32, f32),
}

impl Palette {
    fn for_look(look: &Look) -> Self {
        let [ar, ag, ab] = look.theme.accent;
        let accent = (
            f32::from(ar) / 255.0,
            f32::from(ag) / 255.0,
            f32::from(ab) / 255.0,
        );
        if look.theme.tone == Tone::Light {
            Self {
                panel: (1.0, 1.0, 1.0),
                panel_alpha: 1.0,
                border: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                border_alpha: 0.10,
                line: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                line_alpha: 0.08,
                header_fill: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                header_fill_alpha: 0.035,
                backdrop: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                fg: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                muted: (71.0 / 255.0, 85.0 / 255.0, 105.0 / 255.0),
                subtle: (100.0 / 255.0, 116.0 / 255.0, 139.0 / 255.0),
                faint: (148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0),
                surface: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                surface_alpha: 0.04,
                well: (15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0),
                well_alpha: 0.045,
                accent,
                accent_text: accent,
                green: (22.0 / 255.0, 163.0 / 255.0, 74.0 / 255.0),
                err: (220.0 / 255.0, 38.0 / 255.0, 38.0 / 255.0),
                white: (1.0, 1.0, 1.0),
            }
        } else {
            Self {
                panel: (28.0 / 255.0, 28.0 / 255.0, 31.0 / 255.0),
                panel_alpha: 1.0,
                border: (1.0, 1.0, 1.0),
                border_alpha: 0.11,
                line: (1.0, 1.0, 1.0),
                line_alpha: 0.08,
                header_fill: (1.0, 1.0, 1.0),
                header_fill_alpha: 0.04,
                backdrop: (1.0, 1.0, 1.0),
                fg: (242.0 / 255.0, 245.0 / 255.0, 250.0 / 255.0),
                muted: (186.0 / 255.0, 195.0 / 255.0, 210.0 / 255.0),
                subtle: (148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0),
                faint: (108.0 / 255.0, 120.0 / 255.0, 138.0 / 255.0),
                surface: (1.0, 1.0, 1.0),
                surface_alpha: 0.055,
                well: (1.0, 1.0, 1.0),
                well_alpha: 0.06,
                accent,
                accent_text: (96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0),
                green: (52.0 / 255.0, 199.0 / 255.0, 89.0 / 255.0),
                err: (248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0),
                white: (1.0, 1.0, 1.0),
            }
        }
    }
}

fn center(rect: Rect) -> Point {
    Point::new(
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    )
}

fn moved(rect: Rect, dx: f32, dy: f32) -> Rect {
    Rect::new(
        rect.left + dx,
        rect.top + dy,
        rect.right + dx,
        rect.bottom + dy,
    )
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let r = Rect::new(
        a.left.max(b.left),
        a.top.max(b.top),
        a.right.min(b.right),
        a.bottom.min(b.bottom),
    );
    (r.width() > 0.0 && r.height() > 0.0).then_some(r)
}

impl<L: Clone> Answer<L> {
    pub fn new(dpi: u32, look: &Look) -> Self {
        Self {
            look: *look,
            dpi: dpi.max(1),
            locale_dirty: false,
            visible: false,
            transition: Transition::new(false),
            exiting: false,
            enter_motion: MotionKind::Appear,
            exit_motion: MotionKind::Appear,
            capsule: None,
            capsule_from: CapsuleGeom::ORB,
            capsule_target: CapsuleGeom::ORB,
            capsule_t: 1.0,
            capsule_status_t: 1.0,
            capsule_grow_left: false,
            capsule_plus_fade: 1.0,
            capsule_taken_over_sent: true,
            capsule_outgoing: None,
            capsule_fresh: None,
            capsule_text_scroll: 0.0,
            capsule_wrap_layout: None,
            orb_wave_display: [0.0; 5],
            flight: None,
            view: AnswerView::default(),
            last_text_len: 0,
            rich: RichText::default(),
            earlier_rich: Vec::new(),
            active_rich_turn: None,
            field: TextField::new(MAX_PROMPT_CHARS),
            draft_session: String::new(),
            switch_draft: None,
            voice_as_draft: false,
            scroll: Scroll::default(),
            follow_bottom: true,
            history_scroll: Scroll::default(),
            history_open: false,
            history_items: Vec::new(),
            history_layouts: Vec::new(),
            history_loading: false,
            header_title_layout: None,
            content: Content::default(),
            height: MIN_HEIGHT,
            display_height: MIN_HEIGHT,
            body: Rect::ZERO,
            perm_bar: Rect::ZERO,
            composer: Rect::ZERO,
            field_text: Rect::ZERO,
            x: 0,
            y: 0,
            work: PxRect::default(),
            earlier_open: true,
            steps_open: false,
            reasoning_open: false,
            voice: None,
            levels: [0.0; WAVE_BARS],
            focused: false,
            area: Area::Field,
            clicks: ClickCounter::default(),
            hover: None,
            pressed: None,
            copied: false,
            copied_at: None,
            ime_caret: None,
            epoch: Instant::now(),
        }
    }
    /// 切换会话前交出上一份输入草稿。折叠会释放正文资源，但不改变草稿的归属。
    pub fn with_draft_switch(mut self, switch: fn(&str, &str, &str)) -> Self {
        self.switch_draft = Some(switch);
        self
    }

    /// 语音识别结果先填回输入框，由用户另行确认发送。
    pub fn with_voice_draft(mut self) -> Self {
        self.voice_as_draft = true;
        self
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }
    fn color(&self, rgb: (f32, f32, f32), alpha: f32) -> Color {
        Color::new(rgb.0, rgb.1, rgb.2, alpha)
    }
    fn bounds_for_height(&self, dip_height: f32) -> PxRect {
        let scale = self.scale();
        let width = (WIDTH * scale).round() as i32;
        let height = (dip_height * scale).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let work = self.work;
        let clamp = |value: i32, low: i32, high: i32| value.min(high).max(low);
        let (x, y) = if work.width > 0 && work.height > 0 {
            (
                clamp(self.x, work.x + edge, work.right() - width - edge),
                clamp(self.y, work.y + edge, work.bottom() - height - edge),
            )
        } else {
            (self.x, self.y)
        };
        PxRect::new(x, y, width, height)
    }
    fn capsule_current_geom(&self) -> CapsuleGeom {
        let t = ease_in_out_cubic(self.capsule_t.clamp(0.0, 1.0));
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        CapsuleGeom {
            w: lerp(self.capsule_from.w, self.capsule_target.w),
            h: lerp(self.capsule_from.h, self.capsule_target.h),
            r: lerp(self.capsule_from.r, self.capsule_target.r),
        }
    }
    fn capsule_rect(&self) -> (Rect, f32) {
        let geom = self.capsule_current_geom();
        let left = if self.capsule_grow_left {
            CAPSULE_STAGE_WIDTH - CAPSULE_PAD_X - geom.w
        } else {
            CAPSULE_PAD_X
        };
        (
            Rect::new(
                left,
                CAPSULE_PAD_Y,
                left + geom.w,
                CAPSULE_PAD_Y + geom.h,
            ),
            geom.r,
        )
    }
    fn measure_capsule_target<E: TextEngine>(
        engine: &E,
        phase: CapsulePhase,
        text: &str,
        locale: crate::look::Locale,
    ) -> CapsuleGeom {
        let trimmed = text.trim();
        match phase {
            CapsulePhase::Listening => {
                if trimmed.is_empty() {
                    return CapsuleGeom::ORB;
                }
                let text_max_w = CAPSULE_MAX_WIDTH - 62.0;
                let single_style = paint::label_style(13.5, 500);
                let single_w = engine
                    .layout(trimmed, &single_style, 2000.0, CAPSULE_ORB_SIZE)
                    .map(|l| engine.metrics(&l).width)
                    .unwrap_or(0.0);
                if single_w <= text_max_w {
                    CapsuleGeom {
                        w: (single_w + 64.0).clamp(136.0, CAPSULE_MAX_WIDTH),
                        h: CAPSULE_ORB_SIZE,
                        r: CAPSULE_ORB_RADIUS,
                    }
                } else {
                    let wrap_style = style(13.5, 21.0, 500);
                    let wrapped_h = engine
                        .layout(trimmed, &wrap_style, text_max_w, f32::MAX)
                        .map(|l| engine.metrics(&l).height)
                        .unwrap_or(42.0);
                    let h = (wrapped_h + 24.0).clamp(66.0, CAPSULE_MAX_HEIGHT);
                    CapsuleGeom {
                        w: CAPSULE_MAX_WIDTH,
                        h,
                        r: CAPSULE_WRAP_RADIUS,
                    }
                }
            }
            CapsulePhase::Thinking => {
                let _ = (engine, locale);
                CapsuleGeom {
                    w: DOCK_PILL_WIDTH,
                    h: CAPSULE_THINK_HEIGHT,
                    r: CAPSULE_THINK_RADIUS,
                }
            }
        }
    }
    fn set_capsule_target(&mut self, next: CapsuleGeom, immediate: bool) {
        if immediate {
            self.capsule_from = next;
            self.capsule_target = next;
            self.capsule_t = 1.0;
            return;
        }
        let changed = (next.w - self.capsule_target.w).abs() > 1.0
            || (next.h - self.capsule_target.h).abs() > 1.0
            || (next.r - self.capsule_target.r).abs() > 0.5;
        if changed {
            self.capsule_from = self.capsule_current_geom();
            self.capsule_target = next;
            self.capsule_t = 0.0;
        }
    }
    fn bounds(&self) -> PxRect {
        if self.capsule.is_some() {
            self.bounds_for_capsule()
        } else {
            self.bounds_for_height(self.height)
        }
    }
    /// 当前可见卡片或胶囊的精确屏幕矩形（DesktopPx，扣除胶囊舞台四周透明留白）。
    fn visual_screen_bounds(&self) -> PxRect {
        if self.capsule.is_some() {
            let stage = self.bounds_for_capsule();
            let (vis, _) = self.capsule_rect();
            let scale = self.scale();
            PxRect::new(
                stage.x + (vis.left * scale).round() as i32,
                stage.y + (vis.top * scale).round() as i32,
                (vis.width() * scale).round().max(1.0) as i32,
                (vis.height() * scale).round().max(1.0) as i32,
            )
        } else {
            self.bounds_for_height(self.display_height)
        }
    }
    fn bounds_for_capsule(&self) -> PxRect {
        let scale = self.scale();
        let width = (CAPSULE_STAGE_WIDTH * scale).round() as i32;
        let height = (CAPSULE_STAGE_HEIGHT * scale).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let pad_x = (CAPSULE_PAD_X * scale).round() as i32;
        let pad_y = (CAPSULE_PAD_Y * scale).round() as i32;
        let work = self.work;
        let raw_x = if self.capsule_grow_left {
            // 右缘锚定：self.x 表示视觉胶囊的右边界，舞台向左铺开。
            self.x + pad_x - width
        } else {
            self.x - pad_x
        };
        let raw_y = self.y - pad_y;
        let (x, y) = if work.width > 0 && work.height > 0 {
            // 按当前可见胶囊边缘而非整张透明舞台夹紧，避免拖近右/下边时被透明余白顶向左上。
            let (vis, _) = self.capsule_rect();
            let vis_left = (vis.left * scale).round() as i32;
            let vis_right = (vis.right * scale).round() as i32;
            let vis_top = (vis.top * scale).round() as i32;
            let vis_bottom = (vis.bottom * scale).round() as i32;
            let min_x = work.x + edge - vis_left;
            let max_x = (work.right() - edge - vis_right).max(min_x);
            let min_y = work.y + edge - vis_top;
            let max_y = (work.bottom() - edge - vis_bottom).max(min_y);
            (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
        } else {
            (raw_x, raw_y)
        };
        PxRect::new(x, y, width, height)
    }
    /// 把操作系统回传的窗口外框矩形反推为模型内部锚点：胶囊态需扣回阴影留白与锚定侧。
    fn adopt_window_origin(&mut self, bounds: PxRect) {
        if self.capsule.is_some() {
            let scale = self.scale();
            let pad_x = (CAPSULE_PAD_X * scale).round() as i32;
            let pad_y = (CAPSULE_PAD_Y * scale).round() as i32;
            self.x = if self.capsule_grow_left {
                bounds.right() - pad_x
            } else {
                bounds.x + pad_x
            };
            self.y = bounds.y + pad_y;
        } else {
            self.x = bounds.x;
            self.y = bounds.y;
        }
    }
    fn is_folding_to_dock(&self) -> bool {
        self.flight.as_ref().is_some_and(FlightMorph::is_fold)
    }
    fn fallback_dock_pill_px(&self, motion: MotionKind) -> PxRect {
        let scale = self.scale();
        let card = self.bounds_for_height(self.display_height);
        let w = (DOCK_PILL_WIDTH * scale).round() as i32;
        let h = (DOCK_PILL_HEIGHT * scale).round() as i32;
        let gap = (24.0 * scale).round() as i32;
        let x = match motion {
            MotionKind::LeftDock => card.x - w - gap,
            MotionKind::RightDock | MotionKind::Appear => card.right() + gap,
        };
        PxRect::new(x, card.y, w, h)
    }
    fn capsule_text_fading(&self, now: Instant) -> bool {
        self.capsule_fresh.is_some_and(|(_, at)| {
            now.saturating_duration_since(at).as_secs_f32() * 1000.0 < CAPSULE_TEXT_FADE_MS
        })
    }
    fn animated_bounds(&self) -> PxRect {
        if let Some(flight) = &self.flight {
            return flight.stage_px;
        }
        let mut rect = if self.capsule.is_some() {
            self.bounds_for_capsule()
        } else {
            self.bounds_for_height(self.display_height)
        };
        let scale = self.scale();
        let visual = self.transition.visual();
        if visual < 0.999 {
            let t = 1.0 - ease_in_out_cubic(visual);
            if self.exiting {
                rect.y += (t * DISMISS_SLIDE_DIP * scale).round() as i32;
            } else {
                match self.enter_motion {
                    MotionKind::RightDock => {
                        rect.x += (t * DOCK_ENTER_SLIDE_DIP * scale).round() as i32;
                    }
                    MotionKind::LeftDock => {
                        rect.x -= (t * DOCK_ENTER_SLIDE_DIP * scale).round() as i32;
                    }
                    MotionKind::Appear => {
                        rect.y += (t * APPEAR_SLIDE_DIP * scale).round() as i32;
                    }
                }
            }
        }
        rect
    }
    fn place(&mut self, pointer: (i32, i32), work: PxRect) {
        self.work = work;
        (self.x, self.y) = pointer;
    }

    fn palette(&self) -> Palette {
        Palette::for_look(&self.look)
    }

    fn rich_theme(&self, dim: f32) -> RichTheme {
        let palette = self.palette();
        RichTheme {
            size: BODY_SIZE,
            line_height: BODY_LINE,
            text: self.color(palette.fg, dim),
            muted: self.color(palette.muted, dim),
            link: self.color(palette.accent_text, dim),
            code_fill: self.color(palette.well, palette.well_alpha * 1.4 * dim),
            line: self.color(palette.line, palette.line_alpha * dim),
            quote_bar: self.color(palette.accent, dim),
            header_fill: self.color(palette.header_fill, palette.header_fill_alpha * dim),
            selection: self.color(palette.accent, 0.3),
        }
    }
    fn capsule_think_label(&self) -> &'static str {
        self.look.locale.tr(CAPSULE_THINK_LABEL, "深度思考中…", "Thinking…")
    }
    fn placeholder(&self) -> String {
        let loc = self.look.locale;
        if self.view.is_blank {
            return match &self.view.hotkey {
                Some(key) if self.focused => match loc {
                    crate::look::Locale::ZhHans => format!("输入问题，或按住 {key} 说…"),
                    crate::look::Locale::ZhHant => format!("輸入問題，或按住 {key} 說話…"),
                    crate::look::Locale::En => format!("Ask a question, or hold {key} to speak…"),
                },
                _ => loc
                    .tr(
                        "输入问题或按快捷键说话…",
                        "輸入問題或按快捷鍵說話…",
                        "Ask a question or use hotkey to speak…",
                    )
                    .into(),
            };
        }
        if self.view.streaming {
            return loc
                .tr(
                    "随时插话补充，立即融入当前回答…",
                    "隨時插話補充，立即融入目前回答…",
                    "Add a note anytime to steer this answer…",
                )
                .into();
        }
        match (&self.view.hotkey, self.focused) {
            (Some(key), true) => match loc {
                crate::look::Locale::ZhHans => format!("继续追问，或按住 {key} 说…"),
                crate::look::Locale::ZhHant => format!("繼續追問，或按住 {key} 說話…"),
                crate::look::Locale::En => format!("Follow up, or hold {key} to speak…"),
            },
            _ => loc.tr("继续追问…", "繼續追問…", "Ask a follow-up…").into(),
        }
    }
    fn has_answer_actions(&self) -> bool {
        !self.view.streaming && !self.view.text.is_empty()
    }
    fn show_composer_toggles(&self) -> bool {
        self.view.can_fold
    }
    fn show_steps_expanded(&self) -> bool {
        !self.view.steps.is_empty() && (self.view.streaming || self.steps_open)
    }

    fn permission_bar_height(&self) -> f32 {
        if !self.history_open && self.view.pending_permission.is_some() {
            PERM_BAR_H + PERM_BAR_GAP
        } else {
            0.0
        }
    }

    fn permission_buttons(&self) -> (Rect, Rect) {
        let r = self.perm_bar;
        let top = (r.top + r.bottom - PERM_BTN_H) * 0.5;
        let allow = Rect::new(r.right - 8.0 - PERM_BTN_W, top, r.right - 8.0, top + PERM_BTN_H);
        let deny = moved(allow, -PERM_BTN_W - 6.0, 0.0);
        (deny, allow)
    }

    /// 根据给定窗口高度更新正文、审批条与底部输入区位置，保证高度平滑过渡时底部胶囊始终贴底。
    fn sync_rects_for_height(&mut self, dip_height: f32) {
        let composer_h = if self.history_open {
            0.0
        } else {
            self.composer_height()
        };
        let perm_h = self.permission_bar_height();
        let left_toggles_w = if self.show_composer_toggles() {
            SMALL_BTN * 2.0 + 12.0
        } else {
            0.0
        };
        let right_actions_w = SMALL_BTN * 2.0 + 10.0;
        self.body = Rect::new(
            0.0,
            HEADER,
            WIDTH,
            (dip_height - composer_h - perm_h).max(HEADER + 24.0),
        );
        self.perm_bar = if perm_h > 0.0 {
            let bottom = if composer_h > 0.0 {
                dip_height - composer_h + COMPOSER_PAD - PERM_BAR_GAP
            } else {
                dip_height - COMPOSER_PAD
            };
            Rect::new(COMPOSER_PAD, bottom - PERM_BAR_H, WIDTH - COMPOSER_PAD, bottom)
        } else {
            Rect::ZERO
        };
        self.composer = Rect::new(
            COMPOSER_PAD,
            dip_height - composer_h + COMPOSER_PAD,
            WIDTH - COMPOSER_PAD,
            dip_height - COMPOSER_PAD,
        );
        self.field_text = Rect::new(
            self.composer.left + FIELD_PAD_X + left_toggles_w,
            self.composer.top + FIELD_PAD_Y,
            self.composer.right - right_actions_w - 6.0,
            self.composer.bottom - FIELD_PAD_Y,
        );
    }

    fn composer_height(&self) -> f32 {
        if self.voice.is_some() {
            STRIP_HEIGHT + COMPOSER_PAD * 2.0
        } else if !self.view.can_follow_up {
            0.0
        } else {
            (self.composer.height()).max(42.0) + COMPOSER_PAD * 2.0
        }
    }

    fn history_content_height(&self) -> f32 {
        if self.history_items.is_empty() {
            return 140.0;
        }
        let n = self.history_items.len() as f32;
        8.0 + n * HISTORY_ROW_H + (n - 1.0).max(0.0) * HISTORY_ROW_GAP + 12.0
    }

    fn history_item_rect(&self, index: usize) -> Rect {
        let top = 8.0 + index as f32 * (HISTORY_ROW_H + HISTORY_ROW_GAP);
        Rect::new(0.0, top, WIDTH - PAD_X * 2.0, top + HISTORY_ROW_H)
    }

    fn header_title_max_w(&self) -> f32 {
        let (history, fold, pin, _) = header_buttons(self.view.can_fold);
        let right_edge = history
            .or(fold)
            .map(|r| r.left - 8.0)
            .unwrap_or(pin.left - 8.0);
        let badge_reserve = if self.view.has_screen
            && self.view.vision_supported
            && self.view.has_web
            && self.view.web_supported
        {
            42.0
        } else if (self.view.has_screen && self.view.vision_supported)
            || (self.view.has_web && self.view.web_supported)
        {
            24.0
        } else {
            4.0
        };
        let title_left = PAD_X + 14.0;
        (right_edge - title_left - badge_reserve).max(60.0)
    }

    fn prepare_header_title_layout<T: TextEngine<Layout = L>>(&mut self, engine: &T) {
        let title_max_w = self.header_title_max_w();
        let width_key = (title_max_w * 10.0).round() as i32;
        if self
            .header_title_layout
            .as_ref()
            .is_some_and(|(label, w, _, _)| label == &self.view.label && *w == width_key)
        {
            return;
        }
        let title_style = paint::label_style(13.5, 600);
        let initial = engine.layout(&self.view.label, &title_style, title_max_w, HEADER);
        let raw_w = initial
            .as_ref()
            .map(|l| engine.metrics(l).width)
            .unwrap_or(48.0);
        let title_w = raw_w.min(title_max_w);
        let rect_w = title_w + 4.0;
        let fitted = if raw_w <= rect_w + 0.5 {
            initial
        } else {
            paint::layout_label(engine, &self.view.label, &title_style, rect_w, HEADER)
        };
        self.header_title_layout =
            fitted.map(|layout| (self.view.label.clone(), width_key, layout, title_w));
    }

    fn prepare_history_layouts<T: TextEngine<Layout = L>>(&mut self, engine: &T) {
        if self.history_layouts.len() == self.history_items.len() {
            return;
        }
        let row_w = WIDTH - PAD_X * 2.0;
        let title_style = paint::label_style(13.0, 600);
        let time_style = paint::label_style(11.0, 400);
        let preview_style = paint::label_style(12.0, 400);
        self.history_layouts = self
            .history_items
            .iter()
            .map(|item| {
                let raw_time = engine.layout(&item.time_label, &time_style, 100.0, 22.0);
                let time_w = raw_time
                    .as_ref()
                    .map(|l| engine.metrics(l).width)
                    .unwrap_or(44.0)
                    .min(96.0);
                let time_left = row_w - 10.0 - time_w;
                let title_w = ((time_left - 8.0).max(40.0) - 10.0).max(0.0);
                let time_box_w = (row_w - 10.0 - time_left).max(0.0);
                let time = if raw_time
                    .as_ref()
                    .is_some_and(|l| engine.metrics(l).width <= time_box_w + 0.5)
                {
                    raw_time
                } else {
                    paint::layout_label(engine, &item.time_label, &time_style, time_box_w, 22.0)
                };
                let title = paint::layout_label(engine, &item.title, &title_style, title_w, 22.0);
                let preview = paint::layout_label(
                    engine,
                    &item.preview,
                    &preview_style,
                    (row_w - 20.0).max(0.0),
                    (HISTORY_ROW_H - 36.0).max(0.0),
                );
                HistoryItemLayout {
                    time_w,
                    time,
                    title,
                    preview,
                }
            })
            .collect();
    }

    /// 窗口最终隐藏后释放重量级文本布局、富文本段落与历史列表，避免隐藏态长期占用 DirectWrite/CoreText 内存。
    fn release_hidden_resources(&mut self) {
        self.visible = false;
        self.exiting = false;
        self.capsule = None;
        self.capsule_outgoing = None;
        self.capsule_wrap_layout = None;
        self.capsule_fresh = None;
        self.flight = None;
        self.view = AnswerView::default();
        self.last_text_len = 0;
        self.rich = RichText::default();
        self.earlier_rich = Vec::new();
        self.active_rich_turn = None;
        self.content = Content::default();
        self.history_open = false;
        self.history_loading = false;
        self.history_items = Vec::new();
        self.history_layouts = Vec::new();
        self.header_title_layout = None;
        self.field.clear_layout();
        self.copied = false;
        self.copied_at = None;
    }

    /// 按当前快照重排正文与输入区，更新目标窗口高度；返回目标矩形是否变了。
    fn relayout<T: TextEngine<Layout = L>>(&mut self, engine: &T, fade_now: Option<Instant>) -> bool {
        let before = self.bounds();
        if self.history_open {
            self.prepare_history_layouts(engine);
            let content_h = self.history_content_height();
            self.height = (HEADER + content_h).clamp(HISTORY_MIN_HEIGHT, HISTORY_MAX_HEIGHT);
            self.display_height = self.height;
            self.sync_rects_for_height(self.display_height);
            self.history_scroll
                .set_extent(content_h, self.body.height(), false);
            return before != self.bounds();
        }
        self.history_layouts.clear();
        self.prepare_header_title_layout(engine);

        let prev_answer_top = self.content.answer_top;
        let inner = WIDTH - PAD_X * 2.0;
        let mut content = Content::default();
        let mut y = 6.0;
        let bubble = |engine: &T, text: &str, y: f32| -> (Rect, Option<L>) {
            let max = inner * 0.86 - 24.0;
            let layout = engine.layout(text, &style(SMALL_SIZE, SMALL_LINE, 400), max, f32::MAX);
            let metrics = layout.as_ref().map(|l| engine.metrics(l));
            let (w, h) = metrics.map_or((0.0, SMALL_LINE), |m| (m.width, m.height));
            let rect = Rect::new(inner - w - 24.0, y, inner, y + h + 12.0);
            (rect, layout)
        };
        if !self.view.earlier.is_empty() {
            content.earlier_row = ContentRect {
                rect: Rect::new(0.0, y, inner, y + ROW),
                shown: true,
            };
            y += ROW + 8.0;
            if self.earlier_open {
                self.earlier_rich
                    .resize_with(self.view.earlier.len(), RichText::default);
                if self
                    .active_rich_turn
                    .is_some_and(|idx| idx >= self.earlier_rich.len())
                {
                    self.active_rich_turn = None;
                }
                let theme = self.rich_theme(1.0);
                for (turn, rich) in self.view.earlier.iter().zip(&mut self.earlier_rich) {
                    let (rect, layout) = bubble(engine, &turn.question, y);
                    y = rect.bottom + 8.0;
                    rich.set_markdown(&turn.answer);
                    rich.layout(engine, inner, &theme);
                    content.earlier.push((rect, layout, y));
                    y += rich.height() + GAP * 1.3;
                }
            }
        }
        // 单轮短问题已在顶部标题完整展示时不再重复画右侧气泡，避免顶部左侧大块留白。
        if let Some(question) = &self.view.question {
            let redundant_with_header = self.view.earlier.is_empty()
                && question.trim() == self.view.label.trim();
            if !redundant_with_header && !question.trim().is_empty() {
                let (rect, layout) = bubble(engine, question, y);
                y = rect.bottom + 8.0;
                content.question = Some((rect, layout));
            }
        }
        if !self.view.steps.is_empty() {
            if !self.view.streaming {
                content.steps_summary = ContentRect {
                    rect: Rect::new(0.0, y, inner, y + 22.0),
                    shown: true,
                };
                y += 22.0 + 6.0;
            }
            if self.show_steps_expanded() {
                content.steps_top = Some(y);
                content.steps_count = self.view.steps.len();
                let step_style = paint::label_style(CAPTION_SIZE, 400);
                let step_w = (inner - 20.0).max(0.0);
                content.step_layouts = self
                    .view
                    .steps
                    .iter()
                    .map(|step| {
                        paint::layout_label(engine, &step.label, &step_style, step_w, STEP_ROW)
                    })
                    .collect();
                y += self.view.steps.len() as f32 * STEP_ROW + 6.0;
            }
        }
        if !self.view.reasoning.is_empty() {
            content.reasoning_row = ContentRect {
                rect: Rect::new(0.0, y, inner, y + 22.0),
                shown: true,
            };
            y += 22.0 + 4.0;
            if self.reasoning_open {
                if let Some(layout) = engine.layout(
                    &self.view.reasoning,
                    &style(CAPTION_SIZE, CAPTION_LINE, 400),
                    inner,
                    f32::MAX,
                ) {
                    let h = engine.metrics(&layout).height;
                    content.reasoning_text = Some((layout, y));
                    y += h + GAP;
                }
            }
        }
        content.answer_top = y;
        self.rich.set_markdown_at(&self.view.text, fade_now);
        self.rich.layout(engine, inner, &self.rich_theme(1.0));
        y += self.rich.height();
        let loc = self.look.locale;
        let status = match (&self.view.error, self.view.text.is_empty()) {
            (Some(error), _) => Some((error.clone(), true)),
            (None, true) if self.view.is_blank && !(self.view.vision_supported && self.view.web_supported) => {
                Some((loc.tr("问我任何问题", "問我任何問題", "Ask anything").into(), false))
            }
            (None, true) if self.view.is_blank => Some((
                loc.tr(
                    "问我任何问题，支持看屏理解与联网检索",
                    "問我任何問題，支援螢幕理解與連網檢索",
                    "Ask anything — supports screen context & web search",
                )
                .into(),
                false,
            )),
            (None, true) if self.view.streaming && self.view.steps.is_empty() => {
                Some((
                    loc.tr("正在思考并生成回答…", "正在思考並生成回答…", "Thinking and generating answer…")
                        .into(),
                    false,
                ))
            }
            (None, true) if !self.view.streaming => {
                Some((loc.tr("正在等待回答…", "正在等待回答…", "Waiting for response…").into(), false))
            }
            _ => None,
        };
        if let Some((text, error)) = status {
            if !self.view.text.is_empty() {
                y += GAP;
            }
            if let Some(layout) =
                engine.layout(&text, &style(SMALL_SIZE, SMALL_LINE, 400), inner, f32::MAX)
            {
                let h = engine.metrics(&layout).height;
                content.status = Some((layout, y, error));
                y += h;
            }
        }
        if self.has_answer_actions() {
            y += 10.0;
            let mut x = 0.0;
            if self.view.tts_supported {
                content.tts = ContentRect {
                    rect: Rect::new(x, y, x + BUTTON, y + BUTTON),
                    shown: true,
                };
                x += BUTTON + 2.0;
            }
            content.copy = ContentRect {
                rect: Rect::new(x, y, x + BUTTON, y + BUTTON),
                shown: true,
            };
            x += BUTTON + 2.0;
            if self.view.can_insert {
                content.insert = ContentRect {
                    rect: Rect::new(x, y, x + BUTTON, y + BUTTON),
                    shown: true,
                };
                x += BUTTON + 2.0;
            }
            content.regenerate = ContentRect {
                rect: Rect::new(x, y, x + BUTTON, y + BUTTON),
                shown: true,
            };
            x += BUTTON + 8.0;

            // 右侧紧凑展示来源域名芯片（最多 3 个）。
            let mut cx_right = inner;
            let mut placed: Vec<(ContentRect, String, Option<L>, String)> = Vec::new();
            let chip_style = paint::label_style(11.0, 400);
            for cite in self.view.citations.iter().take(MAX_CITATIONS).rev() {
                let host = if cite.host.is_empty() {
                    cite.title.as_str()
                } else {
                    cite.host.as_str()
                };
                let chip_text: String = host.chars().take(20).collect();
                let measured_layout = engine.layout(&chip_text, &chip_style, 140.0, 22.0);
                let text_w = measured_layout.as_ref().map(|l| engine.metrics(l).width);
                let chip_w = text_w
                    .map(|w| w + 14.0)
                    .unwrap_or(68.0)
                    .clamp(48.0, 148.0);
                if cx_right - chip_w < x {
                    break;
                }
                let chip_rect = Rect::new(cx_right - chip_w, y + 3.0, cx_right, y + BUTTON - 3.0);
                let inner_w = (chip_rect.width() - 14.0).max(0.0);
                let inner_h = chip_rect.height();
                let chip_layout = if text_w.is_some_and(|w| w <= inner_w + 0.5)
                    && (inner_h - 22.0).abs() < 0.01
                {
                    measured_layout
                } else {
                    paint::layout_label(engine, &chip_text, &chip_style, inner_w, inner_h)
                };
                cx_right -= chip_w + 5.0;
                placed.push((
                    ContentRect {
                        rect: chip_rect,
                        shown: true,
                    },
                    chip_text,
                    chip_layout,
                    cite.url.clone(),
                ));
            }
            placed.reverse();
            content.citations = placed;
            y += BUTTON;
        }
        content.height = y + 8.0;
        self.content = content;

        let left_toggles_w = if self.show_composer_toggles() {
            SMALL_BTN * 2.0 + 12.0
        } else {
            0.0
        };
        let right_actions_w = SMALL_BTN * 2.0 + 10.0;
        let composer_box_h = if self.voice.is_some() {
            STRIP_HEIGHT
        } else if !self.view.can_follow_up {
            0.0
        } else {
            let text_w = (WIDTH - COMPOSER_PAD * 2.0 - FIELD_PAD_X * 2.0 - left_toggles_w - right_actions_w - 6.0)
                .max(120.0);
            let field_h = self.field.layout(
                engine,
                &style(SMALL_SIZE, SMALL_LINE, 400),
                text_w,
                FIELD_LINES,
            );
            (field_h + FIELD_PAD_Y * 2.0).max(42.0)
        };
        let composer_h = if composer_box_h > 0.0 {
            composer_box_h + COMPOSER_PAD * 2.0
        } else {
            0.0
        };
        // 先用最新输入盒高度记录到 composer，供 sync_rects_for_height 复用。
        self.composer = Rect::new(0.0, 0.0, WIDTH - COMPOSER_PAD * 2.0, composer_box_h);
        let wanted = HEADER + self.content.height + self.permission_bar_height() + composer_h;
        self.height = wanted.clamp(MIN_HEIGHT, MAX_HEIGHT);
        // 先同步最新窗口高度与正文视口，再更新滚动范围，避免流式增高期间用旧视口高度算错滚动位置导致跳动。
        self.display_height = self.height;
        self.sync_rects_for_height(self.display_height);
        if self.voice.is_none() && self.view.can_follow_up && self.field.is_empty() {
            let placeholder = self.placeholder();
            self.field.prepare_placeholder(
                engine,
                &placeholder,
                &style(SMALL_SIZE, SMALL_LINE, 400),
                self.field_text.width(),
                self.field_text.height(),
            );
        }
        let stick = self.view.streaming && self.follow_bottom;
        let top_delta = self.content.answer_top - prev_answer_top;
        let anchor_shift = !stick && self.scroll.offset() > 0.5 && top_delta.abs() > 0.5;
        if anchor_shift && top_delta < 0.0 {
            self.scroll.shift_immediate(top_delta);
        }
        self.scroll
            .set_extent(self.content.height, self.body.height(), stick);
        if anchor_shift && top_delta > 0.0 {
            self.scroll.shift_immediate(top_delta);
        }
        // 展开飞行中途若流式文本撑高了卡片，同步刷新飞行终点矩形（舞台已预留流式增高余量，不触发窗口重建）。
        let target_px = self.bounds_for_height(self.display_height);
        let scale = self.scale();
        if let Some(flight) = &mut self.flight {
            if !flight.is_fold() {
                flight.to_rect = Rect::new(
                    (target_px.x - flight.stage_px.x) as f32 / scale,
                    (target_px.y - flight.stage_px.y) as f32 / scale,
                    (target_px.right() - flight.stage_px.x) as f32 / scale,
                    (target_px.bottom() - flight.stage_px.y) as f32 / scale,
                );
            }
        }
        before != self.bounds()
    }

    /// 将滚动偏移对齐到整物理像素，确保滚动时段落、列表符号、行内代码底块与正文以严格一致的整像素步长同步移动，消除亚像素四舍五入抖动。
    fn snapped_scroll_y(&self, scroll: &Scroll) -> f32 {
        let scale = self.scale().max(1.0);
        (scroll.display_offset() * scale).round() / scale
    }
    fn on_screen(&self, rect: ContentRect) -> Option<Rect> {
        if !rect.shown {
            return None;
        }
        let r = moved(rect.rect, PAD_X, self.body.top - self.snapped_scroll_y(&self.scroll));
        intersect(r, self.body)
    }
    fn rich_target_at(&self, point: Point) -> (Option<usize>, Point) {
        let content_x = point.x - PAD_X;
        let content_y = point.y - self.body.top + self.snapped_scroll_y(&self.scroll);
        if self.earlier_open {
            for (idx, ((_, _, answer_top), rich)) in
                self.content.earlier.iter().zip(&self.earlier_rich).enumerate()
            {
                if content_y >= *answer_top - 2.0 && content_y <= *answer_top + rich.height() + 2.0
                {
                    return (Some(idx), Point::new(content_x, content_y - *answer_top));
                }
            }
        }
        (None, Point::new(content_x, content_y - self.content.answer_top))
    }
    fn point_for_rich_turn(&self, turn: Option<usize>, point: Point) -> Point {
        let content_x = point.x - PAD_X;
        let content_y = point.y - self.body.top + self.snapped_scroll_y(&self.scroll);
        let top = turn
            .and_then(|idx| self.content.earlier.get(idx).map(|(_, _, y)| *y))
            .unwrap_or(self.content.answer_top);
        Point::new(content_x, content_y - top)
    }
    fn clear_body_selection(&mut self) {
        self.rich.clear_selection();
        for rich in &mut self.earlier_rich {
            rich.clear_selection();
        }
        self.active_rich_turn = None;
    }
    fn body_has_selection(&self) -> bool {
        self.rich.has_selection()
            || (self.earlier_open && self.earlier_rich.iter().any(RichText::has_selection))
    }
    fn body_selected_text(&self) -> Option<String> {
        if self.earlier_open {
            if let Some(idx) = self.active_rich_turn {
                if let Some(text) = self.earlier_rich.get(idx).and_then(RichText::selected_text) {
                    return Some(text);
                }
            }
        }
        self.rich.selected_text().or_else(|| {
            self.earlier_open
                .then(|| self.earlier_rich.iter().find_map(RichText::selected_text))
                .flatten()
        })
    }
    /// 运行中也允许发送：即「中途插话补充」，取消旧流并保留上下文重新生成。
    fn can_send(&self) -> bool {
        self.view.can_follow_up && !self.field.text().trim().is_empty()
    }
    fn send(&mut self, ops: &mut Ops<AnswerAction>) {
        if !self.can_send() {
            return;
        }
        let prompt = self.field.text().trim().to_owned();
        self.field.set_text("");
        ops.push(WindowOp::Action(AnswerAction::Send(prompt)));
    }
    fn refresh<T: TextEngine<Layout = L>>(
        &mut self,
        engine: &T,
        fade_now: Option<Instant>,
        ops: &mut Ops<AnswerAction>,
    ) {
        if self.relayout(engine, fade_now) {
            self.display_height = self.height;
            self.sync_rects_for_height(self.height);
            if self.flight.is_none() {
                ops.push(WindowOp::SetBounds(self.animated_bounds()));
            }
        }
        self.ime_caret = (!self.history_open && self.voice.is_none() && self.area == Area::Field)
            .then(|| self.field.caret_rect(engine))
            .flatten()
            .map(|caret| moved(caret, self.field_text.left, self.field_text.top));
        ops.push(WindowOp::Redraw);
    }
    fn click(&mut self, id: u16, now: Instant, ops: &mut Ops<AnswerAction>) {
        if id >= ID_HISTORY_ITEM_BASE {
            let idx = (id - ID_HISTORY_ITEM_BASE) as usize;
            if let Some(item) = self.history_items.get(idx) {
                self.history_open = false;
                self.hover = None;
                ops.push(WindowOp::Action(AnswerAction::SelectHistory(item.id.clone())));
            }
            return;
        }
        if (ID_CITATION_BASE..ID_CITATION_BASE + MAX_CITATIONS as u16).contains(&id) {
            let idx = (id - ID_CITATION_BASE) as usize;
            if let Some((_, _, _, url)) = self.content.citations.get(idx) {
                ops.push(WindowOp::Action(AnswerAction::OpenLink(url.clone())));
            }
            return;
        }
        match id {
            ID_HISTORY => {
                self.history_open = true;
                self.history_loading = true;
                self.history_scroll = Scroll::default();
                self.hover = None;
                ops.push(WindowOp::Action(AnswerAction::OpenHistory));
            }
            ID_HISTORY_BACK => {
                self.history_open = false;
                self.hover = None;
            }
            ID_HISTORY_NEW => {
                self.history_open = false;
                self.hover = None;
                ops.push(WindowOp::Action(AnswerAction::NewSession));
            }
            ID_FOLD => ops.push(WindowOp::Action(AnswerAction::Fold)),
            ID_PIN => ops.push(WindowOp::Action(AnswerAction::SetPinned(!self.view.pinned))),
            ID_CLOSE => ops.push(WindowOp::Action(AnswerAction::Close)),
            ID_EARLIER => {
                self.earlier_open = !self.earlier_open;
                if !self.earlier_open {
                    for rich in &mut self.earlier_rich {
                        rich.clear_selection();
                    }
                    self.active_rich_turn = None;
                }
            }
            ID_STEPS => self.steps_open = !self.steps_open,
            ID_REASONING => self.reasoning_open = !self.reasoning_open,
            ID_TTS => ops.push(WindowOp::Action(AnswerAction::ToggleTts)),
            ID_REGENERATE => ops.push(WindowOp::Action(AnswerAction::Regenerate)),
            ID_COPY => {
                self.copied = true;
                self.copied_at = Some(now);
                ops.push(WindowOp::Action(AnswerAction::Copy(self.view.text.clone())));
            }
            ID_INSERT => ops.push(WindowOp::Action(AnswerAction::Insert)),
            ID_TOGGLE_SCREEN if self.view.vision_supported => {
                ops.push(WindowOp::Action(AnswerAction::ToggleScreen))
            }
            ID_TOGGLE_WEB if self.view.web_supported => {
                ops.push(WindowOp::Action(AnswerAction::ToggleWeb))
            }
            ID_MIC => ops.push(WindowOp::Action(AnswerAction::StartVoice)),
            ID_SEND => self.send(ops),
            ID_STRIP => ops.push(WindowOp::Action(AnswerAction::StopVoice)),
            ID_PERM_ALLOW => {
                if let Some(prompt) = &self.view.pending_permission {
                    ops.push(WindowOp::Action(AnswerAction::RespondPermission {
                        request_id: prompt.request_id.clone(),
                        allow: true,
                    }));
                }
            }
            ID_PERM_DENY => {
                if let Some(prompt) = &self.view.pending_permission {
                    ops.push(WindowOp::Action(AnswerAction::RespondPermission {
                        request_id: prompt.request_id.clone(),
                        allow: false,
                    }));
                }
            }
            ID_CAPSULE => match self.capsule.as_ref().map(|(phase, _)| *phase) {
                Some(CapsulePhase::Listening) => ops.push(WindowOp::Action(AnswerAction::StopVoice)),
                Some(CapsulePhase::Thinking) => ops.push(WindowOp::Action(AnswerAction::ExpandCapsule)),
                None => {}
            },
            _ => {}
        }
    }

    fn draw_icon_sized<C: Canvas>(
        &self,
        canvas: &mut C,
        icon: &SvgIcon,
        rect: Rect,
        size: f32,
        color: Color,
    ) {
        let c = center(rect);
        canvas.save();
        canvas.concat_transform(Transform {
            scale: size / 24.0,
            dx: c.x - size / 2.0,
            dy: c.y - size / 2.0,
        });
        canvas.stroke_icon(icon, color, Stroke::round(2.0));
        canvas.restore();
    }

    fn draw_icon<C: Canvas>(&self, canvas: &mut C, icon: &SvgIcon, rect: Rect, color: Color) {
        self.draw_icon_sized(canvas, icon, rect, ICON, color);
    }

    fn icon_button<C: Canvas>(
        &self,
        canvas: &mut C,
        id: u16,
        icon: &SvgIcon,
        rect: Rect,
        active: bool,
        opacity: f32,
    ) {
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let backdrop = match (self.pressed == Some(id), self.hover == Some(id)) {
            (true, _) => Some(if light { 0.1 } else { 0.14 }),
            (false, true) => Some(if light { 0.055 } else { 0.08 }),
            _ => None,
        };
        if let Some(alpha) = backdrop {
            canvas.fill_rounded_rect(rect, 6.0, self.color(palette.backdrop, alpha * opacity));
        }
        let color = if active {
            self.color(palette.accent_text, opacity)
        } else if self.hover == Some(id) {
            self.color(palette.fg, opacity)
        } else {
            self.color(palette.subtle, 0.92 * opacity)
        };
        self.draw_icon(canvas, icon, rect, color);
    }

    fn draw_fluid_dots<C: Canvas>(&self, canvas: &mut C, pos: Point, r: f32, gap: f32, color: Color, now: Instant) {
        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
        paint::fluid_dots(canvas, pos, r, gap, color, elapsed);
    }

    fn draw_body<C: Canvas>(&self, canvas: &mut C, now: Instant, opacity: f32)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let dim = (if self.voice.is_some() { 0.45 } else { 1.0 }) * opacity;
        let theme = self.rich_theme(dim);
        let scroll_y = self.snapped_scroll_y(&self.scroll);
        let origin = Point::new(PAD_X, self.body.top - scroll_y);
        let at = |r: Rect| moved(r, origin.x, origin.y);
        let visible = (scroll_y, scroll_y + self.body.height());
        canvas.save();
        canvas.clip_rect(self.body);
        let content = &self.content;

        if content.earlier_row.shown {
            let r = at(content.earlier_row.rect);
            let hovered = self.hover == Some(ID_EARLIER);
            if hovered {
                canvas.fill_rounded_rect(r, 7.0, self.color(palette.surface, palette.surface_alpha * dim));
            }
            let chevron = if self.earlier_open {
                &CHEVRON_DOWN
            } else {
                &CHEVRON_RIGHT
            };
            self.draw_icon_sized(
                canvas,
                chevron,
                Rect::new(r.left, r.top, r.left + 18.0, r.bottom),
                13.0,
                self.color(palette.subtle, dim),
            );
            let summary = self
                .view
                .earlier
                .first()
                .map(|turn| {
                    turn.answer
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim_start_matches(['#', ' '])
                })
                .unwrap_or_default();
            let label = match self.look.locale {
                crate::look::Locale::ZhHans => format!("前 {} 轮 · {summary}", self.view.earlier.len()),
                crate::look::Locale::ZhHant => format!("前 {} 輪 · {summary}", self.view.earlier.len()),
                crate::look::Locale::En => format!("{} earlier · {summary}", self.view.earlier.len()),
            };
            paint::label(
                canvas,
                &label,
                &paint::label_style(CAPTION_SIZE, 400),
                Rect::new(r.left + 20.0, r.top, r.right - 8.0, r.bottom),
                self.color(if hovered { palette.muted } else { palette.subtle }, dim),
            );
        }

        let draw_question = |canvas: &mut C, rect: Rect, layout: &Option<L>| {
            let r = at(rect);
            canvas.fill_rounded_rect(
                r,
                8.0,
                self.color(palette.surface, palette.surface_alpha * dim),
            );
            if let Some(layout) = layout {
                canvas.draw_text(
                    layout,
                    Point::new(r.left + 10.0, r.top + 5.0),
                    self.color(palette.fg, 0.92 * dim),
                    None,
                );
            }
        };
        for ((rect, layout, answer_top), rich) in content.earlier.iter().zip(&self.earlier_rich) {
            draw_question(canvas, *rect, layout);
            rich.draw(
                canvas,
                Point::new(origin.x, origin.y + answer_top),
                (visible.0 - answer_top, visible.1 - answer_top),
                &self.rich_theme(0.92 * dim),
            );
            let divider_y = origin.y + answer_top + rich.height() + GAP * 0.65;
            canvas.fill_rounded_rect(
                Rect::new(
                    origin.x,
                    divider_y,
                    origin.x + (WIDTH - PAD_X * 2.0),
                    divider_y + 1.0,
                ),
                0.0,
                self.color(palette.line, palette.line_alpha * dim),
            );
        }
        if let Some((rect, layout)) = &content.question {
            draw_question(canvas, *rect, layout);
        }

        // 完成后折叠的步骤摘要行（无框线）。
        if content.steps_summary.shown {
            let r = at(content.steps_summary.rect);
            let chevron = if self.steps_open {
                &CHEVRON_DOWN
            } else {
                &CHEVRON_RIGHT
            };
            self.draw_icon_sized(
                canvas,
                chevron,
                Rect::new(r.left, r.top, r.left + 16.0, r.bottom),
                12.0,
                self.color(palette.subtle, dim),
            );
            let label = match self.look.locale {
                crate::look::Locale::ZhHans => format!("已完成 {} 步处理", self.view.steps.len()),
                crate::look::Locale::ZhHant => format!("已完成 {} 步處理", self.view.steps.len()),
                crate::look::Locale::En => format!("{} steps completed", self.view.steps.len()),
            };
            paint::label(
                canvas,
                &label,
                &paint::label_style(CAPTION_SIZE, 400),
                Rect::new(r.left + 18.0, r.top, r.right, r.bottom),
                self.color(
                    if self.hover == Some(ID_STEPS) {
                        palette.muted
                    } else {
                        palette.subtle
                    },
                    dim,
                ),
            );
        }

        // 无框线步骤进度列表。
        if let Some(steps_top) = content.steps_top {
            for (idx, step) in self.view.steps.iter().take(content.steps_count).enumerate() {
                let row_y = origin.y + steps_top + idx as f32 * STEP_ROW;
                let row_rect = Rect::new(origin.x, row_y, origin.x + (WIDTH - PAD_X * 2.0), row_y + STEP_ROW);
                let icon_pos = Point::new(row_rect.left + 7.0, (row_rect.top + row_rect.bottom) * 0.5);
                match step.state {
                    StepState::Done => {
                        self.draw_icon_sized(
                            canvas,
                            &CHECK_ICON,
                            Rect::new(row_rect.left, row_rect.top, row_rect.left + 14.0, row_rect.bottom),
                            11.5,
                            self.color(palette.green, dim),
                        );
                    }
                    StepState::Active => {
                        self.draw_fluid_dots(
                            canvas,
                            Point::new(row_rect.left + 8.0, icon_pos.y),
                            1.85,
                            2.4,
                            self.color(palette.accent_text, dim),
                            now,
                        );
                    }
                    StepState::Pending => {
                        canvas.fill_circle(icon_pos, 2.2, self.color(palette.faint, dim));
                    }
                }
                let text_color = match step.state {
                    StepState::Active => palette.fg,
                    StepState::Done => palette.subtle,
                    StepState::Pending => palette.faint,
                };
                let step_rect =
                    Rect::new(row_rect.left + 20.0, row_rect.top, row_rect.right, row_rect.bottom);
                if let Some(Some(layout)) = content.step_layouts.get(idx) {
                    paint::draw_label_layout(canvas, layout, step_rect, self.color(text_color, dim));
                } else {
                    paint::label(
                        canvas,
                        &step.label,
                        &paint::label_style(CAPTION_SIZE, 400),
                        step_rect,
                        self.color(text_color, dim),
                    );
                }
            }
        }

        if content.reasoning_row.shown {
            let r = at(content.reasoning_row.rect);
            let chevron = if self.reasoning_open {
                &CHEVRON_DOWN
            } else {
                &CHEVRON_RIGHT
            };
            self.draw_icon_sized(
                canvas,
                chevron,
                Rect::new(r.left, r.top, r.left + 16.0, r.bottom),
                12.0,
                self.color(palette.subtle, dim),
            );
            let label = if self.view.streaming && self.view.text.is_empty() {
                self.look.locale.tr("思考中…", "思考中…", "Thinking…")
            } else {
                self.look.locale.tr("思考过程", "思考過程", "Reasoning")
            };
            let color = if self.hover == Some(ID_REASONING) {
                palette.muted
            } else {
                palette.subtle
            };
            paint::label(
                canvas,
                label,
                &paint::label_style(CAPTION_SIZE, 400),
                Rect::new(r.left + 18.0, r.top, r.right, r.bottom),
                self.color(color, dim),
            );
        }
        if let Some((layout, top)) = &content.reasoning_text {
            canvas.draw_text(
                layout,
                Point::new(origin.x, origin.y + top),
                self.color(palette.subtle, dim),
                None,
            );
        }

        let answer_top = content.answer_top;
        self.rich.draw_at(
            canvas,
            Point::new(origin.x, origin.y + answer_top),
            (visible.0 - answer_top, visible.1 - answer_top),
            &theme,
            Some(now),
        );
        if let Some((layout, top, error)) = &content.status {
            let rgb = if *error { palette.err } else { palette.subtle };
            let show_dots = !*error && self.view.streaming && self.view.text.is_empty();
            let text_dx = if show_dots {
                let dots_y = origin.y + top + SMALL_LINE * 0.5;
                self.draw_fluid_dots(
                    canvas,
                    Point::new(origin.x + 10.0, dots_y),
                    2.2,
                    3.0,
                    self.color(palette.accent_text, dim),
                    now,
                );
                26.0
            } else {
                0.0
            };
            canvas.draw_text(
                layout,
                Point::new(origin.x + text_dx, origin.y + top),
                self.color(rgb, dim),
                None,
            );
        }

        // 纯图标动作栏（零文字按钮）+ 右侧轻量引用域名芯片。
        if content.tts.shown {
            let icon = if self.view.tts_playing {
                &STOP_ICON
            } else {
                &VOLUME_ICON
            };
            self.icon_button(
                canvas,
                ID_TTS,
                icon,
                at(content.tts.rect),
                self.view.tts_playing,
                dim,
            );
        }
        if content.copy.shown {
            let icon = if self.copied { &CHECK_ICON } else { &COPY_ICON };
            self.icon_button(canvas, ID_COPY, icon, at(content.copy.rect), self.copied, dim);
        }
        if content.insert.shown {
            self.icon_button(
                canvas,
                ID_INSERT,
                &INSERT_ICON,
                at(content.insert.rect),
                self.hover == Some(ID_INSERT),
                dim,
            );
        }
        if content.regenerate.shown {
            self.icon_button(
                canvas,
                ID_REGENERATE,
                &REGENERATE_ICON,
                at(content.regenerate.rect),
                false,
                dim,
            );
        }
        for (idx, (chip, host, chip_layout, _)) in content.citations.iter().enumerate() {
            let chip_id = ID_CITATION_BASE + idx as u16;
            let r = at(chip.rect);
            let hovered = self.hover == Some(chip_id);
            canvas.fill_rounded_rect(
                r,
                6.0,
                self.color(
                    palette.surface,
                    if hovered {
                        palette.surface_alpha * 1.9
                    } else {
                        palette.surface_alpha
                    } * dim,
                ),
            );
            let label_rect = Rect::new(r.left + 7.0, r.top, r.right - 7.0, r.bottom);
            let label_color =
                self.color(if hovered { palette.accent_text } else { palette.subtle }, dim);
            if let Some(layout) = chip_layout {
                paint::draw_label_layout(canvas, layout, label_rect, label_color);
            } else {
                paint::label(
                    canvas,
                    host,
                    &paint::label_style(11.0, 400),
                    label_rect,
                    label_color,
                );
            }
        }

        canvas.restore();
        self.scroll
            .draw(canvas, self.body, self.color(palette.border, palette.border_alpha * opacity));
    }

    fn draw_history<C: Canvas>(&self, canvas: &mut C, opacity: f32)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let origin = Point::new(PAD_X, self.body.top - self.snapped_scroll_y(&self.history_scroll));
        canvas.save();
        canvas.clip_rect(self.body);

        if self.history_loading && self.history_items.is_empty() {
            let mut st = paint::label_style(SMALL_SIZE, 400);
            st.align = TextAlign::Center;
            paint::label(
                canvas,
                self.look.locale.tr("正在载入历史记录…", "正在載入歷史紀錄…", "Loading history…"),
                &st,
                Rect::new(PAD_X, self.body.top + 36.0, WIDTH - PAD_X, self.body.top + 64.0),
                self.color(palette.subtle, 0.9 * opacity),
            );
        } else if self.history_items.is_empty() {
            let mut st = paint::label_style(SMALL_SIZE, 400);
            st.align = TextAlign::Center;
            paint::label(
                canvas,
                self.look.locale.tr("暂无智能助手历史记录", "尚無智慧助手歷史紀錄", "No assistant history yet"),
                &st,
                Rect::new(PAD_X, self.body.top + 36.0, WIDTH - PAD_X, self.body.top + 64.0),
                self.color(palette.subtle, 0.85 * opacity),
            );
        } else {
            let title_style = paint::label_style(13.0, 600);
            let time_style = paint::label_style(11.0, 400);
            let preview_style = paint::label_style(12.0, 400);
            for (idx, item) in self.history_items.iter().enumerate() {
                let raw = self.history_item_rect(idx);
                let rect = moved(raw, origin.x, origin.y);
                if rect.bottom < self.body.top || rect.top > self.body.bottom {
                    continue;
                }
                let id = ID_HISTORY_ITEM_BASE + idx as u16;
                let hovered = self.hover == Some(id);
                let pressed = self.pressed == Some(id);
                if hovered || pressed {
                    canvas.fill_rounded_rect(
                        rect,
                        8.0,
                        self.color(
                            palette.surface,
                            if pressed {
                                palette.surface_alpha * 2.2
                            } else {
                                palette.surface_alpha * 1.45
                            } * opacity,
                        ),
                    );
                }
                let cached = self.history_layouts.get(idx);
                let time_w = cached.map(|c| c.time_w).unwrap_or_else(|| {
                    canvas
                        .text()
                        .layout(&item.time_label, &time_style, 100.0, 22.0)
                        .map(|l| canvas.text().metrics(&l).width)
                        .unwrap_or(44.0)
                        .min(96.0)
                });
                let time_left = rect.right - 10.0 - time_w;
                let title_rect = Rect::new(
                    rect.left + 10.0,
                    rect.top + 6.0,
                    (time_left - 8.0).max(rect.left + 40.0),
                    rect.top + 28.0,
                );
                let time_rect = Rect::new(time_left, rect.top + 6.0, rect.right - 10.0, rect.top + 28.0);
                let preview_rect =
                    Rect::new(rect.left + 10.0, rect.top + 29.0, rect.right - 10.0, rect.bottom - 7.0);
                let title_color = self.color(palette.fg, 0.94 * opacity);
                let time_color = self.color(palette.faint, 0.95 * opacity);
                let preview_color =
                    self.color(if hovered { palette.muted } else { palette.subtle }, 0.92 * opacity);
                if let Some(layout) = cached.and_then(|c| c.title.as_ref()) {
                    paint::draw_label_layout(canvas, layout, title_rect, title_color);
                } else {
                    paint::label(canvas, &item.title, &title_style, title_rect, title_color);
                }
                if let Some(layout) = cached.and_then(|c| c.time.as_ref()) {
                    paint::draw_label_layout(canvas, layout, time_rect, time_color);
                } else {
                    paint::label(canvas, &item.time_label, &time_style, time_rect, time_color);
                }
                if let Some(layout) = cached.and_then(|c| c.preview.as_ref()) {
                    paint::draw_label_layout(canvas, layout, preview_rect, preview_color);
                } else {
                    paint::label(canvas, &item.preview, &preview_style, preview_rect, preview_color);
                }
            }
        }

        canvas.restore();
        self.history_scroll
            .draw(canvas, self.body, self.color(palette.border, palette.border_alpha * opacity));
    }

    fn composer_btn_top(&self) -> f32 {
        let c = self.composer;
        if c.height() <= 46.0 {
            (c.top + c.bottom - SMALL_BTN) * 0.5
        } else {
            c.bottom - 8.0 - SMALL_BTN
        }
    }

    fn toggle_screen_rect(&self) -> Rect {
        let c = self.composer;
        let top = self.composer_btn_top();
        Rect::new(c.left + 7.0, top, c.left + 7.0 + SMALL_BTN, top + SMALL_BTN)
    }

    fn toggle_web_rect(&self) -> Rect {
        let s = self.toggle_screen_rect();
        moved(s, SMALL_BTN + 2.0, 0.0)
    }

    fn mic_button(&self) -> Rect {
        let send = self.send_button();
        moved(send, -SMALL_BTN - 4.0, 0.0)
    }

    fn send_button(&self) -> Rect {
        let c = self.composer;
        let size = SMALL_BTN;
        let top = self.composer_btn_top();
        Rect::new(c.right - 7.0 - size, top, c.right - 7.0, top + size)
    }

    fn draw_permission_bar<C: Canvas>(&self, canvas: &mut C, opacity: f32)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let Some(prompt) = &self.view.pending_permission else {
            return;
        };
        if self.perm_bar.height() <= 0.0 {
            return;
        }
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let r = self.perm_bar;
        // 与 DESIGN.md `--color-warn` (#F59E0B) 对齐的警告底色。
        let warn_rgb = (245.0 / 255.0, 158.0 / 255.0, 11.0 / 255.0);
        canvas.fill_rounded_rect(
            r,
            8.0,
            Color::new(
                warn_rgb.0,
                warn_rgb.1,
                warn_rgb.2,
                (if light { 0.11 } else { 0.15 }) * opacity,
            ),
        );
        canvas.stroke_rounded_rect(
            Rect::new(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
            7.5,
            Color::new(warn_rgb.0, warn_rgb.1, warn_rgb.2, 0.36 * opacity),
            Stroke::plain(1.0),
        );

        let (deny_rect, allow_rect) = self.permission_buttons();
        let text_left = r.left + 10.0;
        let text_right = (deny_rect.left - 8.0).max(text_left + 40.0);
        let title = if prompt.title.trim().is_empty() {
            self.look
                .locale
                .tr("Agent 请求执行操作", "Agent 請求執行操作", "Agent requests action")
        } else {
            prompt.title.trim()
        };
        if prompt.detail.trim().is_empty() {
            paint::label(
                canvas,
                title,
                &paint::label_style(12.0, 600),
                Rect::new(text_left, r.top, text_right, r.bottom),
                self.color(palette.fg, 0.95 * opacity),
            );
        } else {
            paint::label(
                canvas,
                title,
                &paint::label_style(12.0, 600),
                Rect::new(text_left, r.top + 4.0, text_right, r.top + 22.0),
                self.color(palette.fg, 0.95 * opacity),
            );
            paint::label(
                canvas,
                prompt.detail.trim(),
                &paint::label_style(11.0, 400),
                Rect::new(text_left, r.top + 21.0, text_right, r.bottom - 4.0),
                self.color(palette.subtle, 0.92 * opacity),
            );
        }

        let deny_hovered = self.hover == Some(ID_PERM_DENY);
        let deny_pressed = self.pressed == Some(ID_PERM_DENY);
        let deny_bg_alpha = if deny_pressed {
            palette.surface_alpha * 2.6
        } else if deny_hovered {
            palette.surface_alpha * 1.9
        } else {
            palette.surface_alpha * 1.25
        };
        canvas.fill_rounded_rect(deny_rect, 6.0, self.color(palette.surface, deny_bg_alpha * opacity));
        canvas.stroke_rounded_rect(
            Rect::new(
                deny_rect.left + 0.5,
                deny_rect.top + 0.5,
                deny_rect.right - 0.5,
                deny_rect.bottom - 0.5,
            ),
            5.5,
            self.color(palette.border, palette.border_alpha * opacity),
            Stroke::plain(1.0),
        );
        let mut btn_style = paint::label_style(11.5, 500);
        btn_style.align = TextAlign::Center;
        paint::label(
            canvas,
            self.look.locale.tr("拒绝", "拒絕", "Deny"),
            &btn_style,
            deny_rect,
            self.color(palette.fg, 0.88 * opacity),
        );

        let allow_hovered = self.hover == Some(ID_PERM_ALLOW);
        let allow_pressed = self.pressed == Some(ID_PERM_ALLOW);
        let allow_alpha = if allow_pressed {
            0.82
        } else if allow_hovered {
            0.94
        } else {
            1.0
        };
        canvas.fill_rounded_rect(
            allow_rect,
            6.0,
            self.color(palette.accent, allow_alpha * opacity),
        );
        paint::label(
            canvas,
            self.look.locale.tr("允许", "允許", "Allow"),
            &btn_style,
            allow_rect,
            self.color(palette.white, opacity),
        );
    }

    fn draw_composer<C: Canvas>(&self, canvas: &mut C, opacity: f32)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let r = self.composer;
        if let Some((text, hotkey)) = &self.voice {
            let hovered = self.hover == Some(ID_STRIP);
            canvas.fill_rounded_rect(r, 11.0, self.color(palette.accent, 0.12 * opacity));
            canvas.stroke_rounded_rect(
                Rect::new(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
                11.0,
                self.color(palette.accent, (if hovered { 0.7 } else { 0.45 }) * opacity),
                Stroke::plain(1.0),
            );
            let wave_top = r.top + 12.0;
            let bar = 3.0;
            let gap = 3.0;
            let total = WAVE_BARS as f32 * (bar + gap) - gap;
            let mut x = center(r).x - total / 2.0;
            let half = (WAVE_BARS - 1) / 2;
            for i in 0..WAVE_BARS {
                let steps = i.abs_diff(half);
                let level = self.levels[WAVE_BARS - 1 - steps * 2];
                let distance = steps as f32 / half as f32;
                let h = (4.0 + 24.0 * level * (1.0 - distance * 0.45)).clamp(4.0, 28.0);
                let y = wave_top + (28.0 - h) / 2.0;
                canvas.fill_rounded_rect(
                    Rect::new(x, y, x + bar, y + h),
                    1.5,
                    self.color(palette.accent_text, opacity),
                );
                x += bar + gap;
            }
            let shown = if text.is_empty() {
                self.look.locale.tr("请说…", "請說…", "Speak…")
            } else {
                text.as_str()
            };
            let mut line = style(15.0, 24.0, 400);
            line.align = TextAlign::Center;
            line.wrap = false;
            if let Some(layout) = canvas.text().layout(shown, &line, r.width() - 24.0, 24.0) {
                canvas.draw_text(
                    &layout,
                    Point::new(r.left + 12.0, r.top + 44.0),
                    self.color(if text.is_empty() { palette.subtle } else { palette.fg }, opacity),
                    None,
                );
            }
            let hint = match (&self.view.hotkey, hotkey, self.look.locale) {
                (_, _, loc) if self.voice_as_draft => loc
                    .tr(
                        "说完点这里填入 · Esc 取消",
                        "說完點這裡填入 · Esc 取消",
                        "Click to fill in · Esc to cancel",
                    )
                    .into(),
                (Some(key), true, crate::look::Locale::ZhHans) => format!("松开 {key} 发送 · Esc 取消"),
                (Some(key), true, crate::look::Locale::ZhHant) => format!("放開 {key} 送出 · Esc 取消"),
                (Some(key), true, crate::look::Locale::En) => format!("Release {key} to send · Esc to cancel"),
                (_, _, loc) => loc
                    .tr(
                        "说完点这里发送 · Esc 取消",
                        "說完點這裡送出 · Esc 取消",
                        "Click here to send · Esc to cancel",
                    )
                    .into(),
            };
            let mut caption = paint::label_style(CAPTION_SIZE, 400);
            caption.align = TextAlign::Center;
            paint::label(
                canvas,
                &hint,
                &caption,
                Rect::new(r.left, r.bottom - 26.0, r.right, r.bottom - 8.0),
                self.color(palette.subtle, opacity),
            );
            return;
        }
        if !self.view.can_follow_up {
            return;
        }

        // 柔和底色输入胶囊，未聚焦时不画硬框线。
        canvas.fill_rounded_rect(r, 10.0, self.color(palette.well, palette.well_alpha * opacity));
        if self.focused && self.area == Area::Field {
            canvas.stroke_rounded_rect(
                Rect::new(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
                9.5,
                self.color(palette.accent, 0.42 * opacity),
                Stroke::plain(1.0),
            );
        }

        if self.show_composer_toggles() {
            let screen_rect = self.toggle_screen_rect();
            let web_rect = self.toggle_web_rect();
            let screen_active = self.view.has_screen && self.view.vision_supported;
            let web_active = self.view.has_web && self.view.web_supported;
            self.icon_button(canvas, ID_TOGGLE_SCREEN, &SCREEN_ICON, screen_rect, screen_active, opacity);
            self.icon_button(canvas, ID_TOGGLE_WEB, &GLOBE_ICON, web_rect, web_active, opacity);
        }

        self.field.draw(
            canvas,
            self.field_text,
            &self.placeholder(),
            &style(SMALL_SIZE, SMALL_LINE, 400),
            &FieldColors {
                text: self.color(palette.fg, opacity),
                placeholder: self.color(palette.faint, opacity),
                caret: self.color(palette.fg, opacity),
                selection: self.color(palette.accent, 0.3 * opacity),
            },
            self.focused && self.area == Area::Field && opacity > 0.8,
        );

        let mic = self.mic_button();
        self.icon_button(canvas, ID_MIC, &MIC_ICON, mic, false, opacity);

        let send = self.send_button();
        if self.can_send() {
            canvas.fill_rounded_rect(send, 8.0, self.color(palette.accent, opacity));
            self.draw_icon_sized(canvas, &SEND_ICON, send, 14.0, self.color(palette.white, opacity));
        } else {
            canvas.fill_rounded_rect(
                send,
                8.0,
                self.color(palette.surface, palette.surface_alpha * 1.1 * opacity),
            );
            self.draw_icon_sized(canvas, &SEND_ICON, send, 14.0, self.color(palette.faint, 0.9 * opacity));
        }
    }

    fn tooltip_for_hover(&self) -> Option<(Rect, &'static str)> {
        let id = self.hover?;
        let loc = self.look.locale;
        if self.history_open {
            let (back, new_btn, pin, close) = history_header_buttons();
            return match id {
                ID_HISTORY_BACK => Some((back, loc.tr("返回当前对话", "返回目前對話", "Back to chat"))),
                ID_HISTORY_NEW => Some((new_btn, loc.tr("新建对话", "新增對話", "New chat"))),
                ID_PIN => Some((pin, if self.view.pinned { loc.tr("取消置顶", "取消置頂", "Unpin") } else { loc.tr("置顶窗口", "視窗置頂", "Pin window") })),
                ID_CLOSE => Some((close, loc.tr("关闭", "關閉", "Close"))),
                _ => None,
            };
        }
        let (history, fold, pin, close) = header_buttons(self.view.can_fold);
        match id {
            ID_HISTORY if self.view.can_fold => Some((history?, loc.tr("历史记录", "歷史紀錄", "History"))),
            ID_FOLD if self.view.can_fold => Some((fold?, loc.tr("挂起为桌面气泡", "收合為桌面氣泡", "Minimize to bubble"))),
            ID_PIN => Some((pin, if self.view.pinned { loc.tr("取消置顶", "取消置頂", "Unpin") } else { loc.tr("置顶窗口", "視窗置頂", "Pin window") })),
            ID_CLOSE => Some((close, loc.tr("关闭", "關閉", "Close"))),
            ID_TTS => self
                .on_screen(self.content.tts)
                .map(|r| (r, if self.view.tts_playing { loc.tr("停止朗读", "停止朗讀", "Stop reading") } else { loc.tr("朗读回答", "朗讀回答", "Read aloud") })),
            ID_COPY => self
                .on_screen(self.content.copy)
                .map(|r| (r, if self.copied { loc.tr("已复制", "已複製", "Copied") } else { loc.tr("复制全文", "複製全文", "Copy all") })),
            ID_INSERT => self
                .on_screen(self.content.insert)
                .map(|r| (r, loc.tr("插入到光标处", "插入到游標處", "Insert at cursor"))),
            ID_REGENERATE => self
                .on_screen(self.content.regenerate)
                .map(|r| (r, loc.tr("重新生成", "重新生成", "Regenerate"))),
            ID_TOGGLE_SCREEN if self.show_composer_toggles() => Some((
                self.toggle_screen_rect(),
                if !self.view.vision_supported {
                    loc.tr("当前模型无视觉，自动回退文字上下文", "目前模型不支援視覺，自動改用文字脈絡", "Model lacks vision; using text context")
                } else if self.view.has_screen {
                    loc.tr("看屏截图：已开启", "螢幕截圖：已開啟", "Screen capture: On")
                } else {
                    loc.tr("看屏截图：已关闭", "螢幕截圖：已關閉", "Screen capture: Off")
                },
            )),
            ID_TOGGLE_WEB if self.show_composer_toggles() => Some((
                self.toggle_web_rect(),
                if !self.view.web_supported {
                    loc.tr("当前模型不支持联网", "目前模型不支援連網", "Web search not supported by model")
                } else if self.view.has_web {
                    loc.tr("联网搜索：已开启", "連網搜尋：已開啟", "Web search: On")
                } else {
                    loc.tr("联网搜索：已关闭", "連網搜尋：已關閉", "Web search: Off")
                },
            )),
            ID_MIC if self.view.can_follow_up && self.voice.is_none() => Some((
                self.mic_button(),
                if self.view.streaming { loc.tr("语音插话补充", "語音插話補充", "Voice interject") } else { loc.tr("语音追问", "語音追問", "Voice follow-up") },
            )),
            ID_SEND if self.view.can_follow_up && self.voice.is_none() => Some((
                self.send_button(),
                if self.view.streaming { loc.tr("插话补充", "插話補充", "Interject") } else { loc.tr("发送", "送出", "Send") },
            )),
            _ => None,
        }
    }

    fn draw_tooltip<C: Canvas>(&self, canvas: &mut C) {
        let Some((anchor, text)) = self.tooltip_for_hover() else {
            return;
        };
        let style = paint::label_style(11.0, 400);
        let layout = canvas.text().layout(text, &style, 260.0, 22.0);
        let tw = layout
            .as_ref()
            .map(|l| canvas.text().metrics(l).width + 14.0)
            .unwrap_or(72.0);
        let th = 22.0;
        let x = (center(anchor).x - tw * 0.5).clamp(8.0, WIDTH - tw - 8.0);
        let y = if anchor.top > th + 10.0 {
            anchor.top - th - 5.0
        } else {
            anchor.bottom + 5.0
        };
        let box_rect = Rect::new(x, y, x + tw, y + th);
        canvas.fill_rounded_rect(box_rect, 6.0, Color::new(0.08, 0.09, 0.11, 0.92));
        canvas.stroke_rounded_rect(
            Rect::new(box_rect.left + 0.5, box_rect.top + 0.5, box_rect.right - 0.5, box_rect.bottom - 0.5),
            5.5,
            Color::new(1.0, 1.0, 1.0, 0.12),
            Stroke::plain(1.0),
        );
        let text_rect =
            Rect::new(box_rect.left + 7.0, box_rect.top, box_rect.right - 7.0, box_rect.bottom);
        let text_color = Color::new(0.96, 0.97, 0.99, 0.96);
        if let Some(layout) = layout {
            paint::draw_label_layout(canvas, &layout, text_rect, text_color);
        }
    }

    fn draw_capsule<C: Canvas>(&self, canvas: &mut C, phase: CapsulePhase, text: &str, now: Instant)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let (rect, radius) = self.capsule_rect();
        let hovered = self.hover == Some(ID_CAPSULE);

        // 1:1 复刻悬浮球外观：圆球态时用悬浮球底色与清晰品牌蓝/白描边，随展开丝滑过渡为卡片边框。
        let orb_factor = if phase == CapsulePhase::Listening {
            1.0 - ((rect.width() - CAPSULE_ORB_SIZE) / 56.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_color = if light {
            Color::new(1.0, 1.0, 1.0, 1.0)
        } else {
            let orb_dark = (24.0 / 255.0, 27.0 / 255.0, 34.0 / 255.0);
            let mix = |a: f32, b: f32| a + (b - a) * orb_factor;
            Color::new(
                mix(palette.panel.0, orb_dark.0),
                mix(palette.panel.1, orb_dark.1),
                mix(palette.panel.2, orb_dark.2),
                1.0,
            )
        };
        let base_border_alpha = if hovered {
            palette.border_alpha + 0.08
        } else {
            palette.border_alpha
        };
        let (orb_border_rgb, orb_border_alpha) = if light {
            (palette.accent, 0.55)
        } else {
            ((1.0, 1.0, 1.0), if hovered { 0.44 } else { 0.34 })
        };
        let mix = |a: f32, b: f32| a + (b - a) * orb_factor;
        let border_color = Color::new(
            mix(palette.border.0, orb_border_rgb.0),
            mix(palette.border.1, orb_border_rgb.1),
            mix(palette.border.2, orb_border_rgb.2),
            mix(base_border_alpha, orb_border_alpha),
        );

        paint::soft_rounded_shadow(
            canvas,
            rect,
            radius,
            light,
            1.0,
            if hovered { 0.4 } else { 0.0 },
        );
        canvas.fill_rounded_rect(rect, radius, fill_color);
        canvas.stroke_rounded_rect(
            Rect::new(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5),
            (radius - 0.5).max(0.0),
            border_color,
            Stroke::plain(1.0),
        );

        canvas.save();
        canvas.clip_rect(rect);
        // 阶段切换（如聆听 → 深度思考中）时旧内容向上微漂柔和淡出，与新内容无割裂交接。
        if let Some((out_phase, out_text, out_p)) = &self.capsule_outgoing {
            let out_ease = ease_in_out_cubic(out_p.clamp(0.0, 1.0));
            let out_alpha = 1.0 - out_ease;
            if out_alpha > 0.01 {
                let shifted = moved(rect, 0.0, -5.0 * out_ease);
                self.draw_capsule_contents(
                    canvas, shifted, *out_phase, out_text, out_alpha, false, now,
                );
            }
        }
        self.draw_capsule_contents(canvas, rect, phase, text, 1.0, true, now);
        canvas.restore();
    }

    fn draw_capsule_contents<C: Canvas>(
        &self,
        canvas: &mut C,
        rect: Rect,
        phase: CapsulePhase,
        text: &str,
        opacity: f32,
        apply_fresh_tint: bool,
        now: Instant,
    ) where
        C::Text: TextEngine<Layout = L>,
    {
        if opacity <= 0.01 {
            return;
        }
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let trimmed = text.trim();
        let w = rect.width();
        let h = rect.height();
        match phase {
            CapsulePhase::Listening => {
                // 从停靠栏 `+`（34×34）原位变身初期：`+` 柔和淡出，5 柱声纹自球心柔和浮现。
                let plus_fade = self.capsule_plus_fade.clamp(0.0, 1.0);
                if plus_fade < 0.45 {
                    let plus_alpha = (1.0 - ease_in_out_cubic((plus_fade / 0.45).clamp(0.0, 1.0))) * opacity;
                    if plus_alpha > 0.01 {
                        self.draw_icon_sized(
                            canvas,
                            &PLUS_ICON,
                            rect,
                            15.0,
                            self.color(palette.subtle, plus_alpha),
                        );
                    }
                }
                let wave_reveal = if plus_fade < 0.999 {
                    ease_out_cubic(((plus_fade - 0.20) / 0.80).clamp(0.0, 1.0))
                } else {
                    1.0
                };
                // 同一组 5 柱悬浮球声纹从球心平滑滑移至左侧并略微收紧，全过程连续无跳变。
                let stretch = ease_out_cubic(((w - CAPSULE_ORB_SIZE) / 56.0).clamp(0.0, 1.0));
                let orb_area = rect.height().min(CAPSULE_ORB_SIZE) * orb::ORB_WAVE_AREA_RATIO;
                let area = orb_area + (22.0 - orb_area) * stretch;
                let wave_cx = (rect.left + w * 0.5) * (1.0 - stretch) + (rect.left + 25.0) * stretch;
                let wave_cy = rect.top + rect.height().min(CAPSULE_ORB_SIZE) * 0.5;
                if wave_reveal > 0.01 {
                    let wave_color = if light {
                        self.color(palette.accent, opacity * wave_reveal)
                    } else {
                        Color::new(241.0 / 255.0, 245.0 / 255.0, 249.0 / 255.0, opacity * wave_reveal)
                    };
                    orb::ORB_WAVE_BARS.draw(
                        canvas,
                        self.dpi,
                        Point::new(wave_cx - area * 0.5, wave_cy - area * 0.5),
                        area,
                        &self.orb_wave_display,
                        wave_color,
                    );
                }

                // 容器展开出文本宽度后，文字伴随轻微水平滑入与软透明度出现。
                let text_reveal = ease_out_cubic(((w - CAPSULE_ORB_SIZE - 16.0) / 58.0).clamp(0.0, 1.0));
                if trimmed.is_empty() || text_reveal <= 0.01 {
                    return;
                }
                let text_dx = (1.0 - text_reveal) * 8.0;
                let text_alpha = opacity * text_reveal;
                let text_box = Rect::new(
                    rect.left + 46.0,
                    rect.top + 12.0,
                    rect.right - 16.0,
                    rect.bottom - 12.0,
                );
                if text_box.width() <= 8.0 {
                    return;
                }

                // 实时识别末尾新增文字做 200ms 软淡入，不生硬跳字。
                let fresh_tint = apply_fresh_tint.then(|| {
                    let (prefix_u16, at) = self.capsule_fresh?;
                    let ms = now.saturating_duration_since(at).as_secs_f32() * 1000.0;
                    if ms >= CAPSULE_TEXT_FADE_MS {
                        return None;
                    }
                    let total_u16 = trimmed.encode_utf16().count() as u32;
                    if prefix_u16 >= total_u16 {
                        return None;
                    }
                    let t = ease_out_cubic((ms / CAPSULE_TEXT_FADE_MS).clamp(0.0, 1.0));
                    Some(TextTint {
                        utf16_start: prefix_u16,
                        utf16_len: total_u16 - prefix_u16,
                        color: self.color(palette.fg, 0.95 * text_alpha * (0.14 + 0.86 * t)),
                    })
                }).flatten();

                if h <= CAPSULE_ORB_SIZE + 4.0 {
                    let st = paint::label_style(13.5, 500);
                    let clip = Rect::new(text_box.left, rect.top, text_box.right, rect.bottom);
                    if let Some(layout) = canvas.text().layout(trimmed, &st, clip.width(), clip.height()) {
                        canvas.save();
                        canvas.clip_rect(clip);
                        canvas.draw_text(
                            &layout,
                            Point::new(clip.left + text_dx, clip.top),
                            self.color(palette.fg, 0.95 * text_alpha),
                            fresh_tint,
                        );
                        canvas.restore();
                    }
                } else {
                    let width_key = (text_box.width() * 10.0).round() as i32;
                    let cached = self
                        .capsule_wrap_layout
                        .as_ref()
                        .filter(|(cached_text, cached_w, _, _)| {
                            cached_text == trimmed && *cached_w == width_key
                        });
                    if let Some((_, _, layout, content_h)) = cached {
                        let max_scroll = (*content_h - text_box.height()).max(0.0);
                        let scroll_y = self.capsule_text_scroll.clamp(0.0, max_scroll);
                        canvas.save();
                        canvas.clip_rect(text_box);
                        canvas.draw_text(
                            layout,
                            Point::new(text_box.left + text_dx, text_box.top - scroll_y),
                            self.color(palette.fg, 0.95 * text_alpha),
                            fresh_tint,
                        );
                        canvas.restore();
                    } else {
                        let wrap_style = style(13.5, 21.0, 500);
                        if let Some(layout) =
                            canvas
                                .text()
                                .layout(trimmed, &wrap_style, text_box.width(), f32::MAX)
                        {
                            let m = canvas.text().metrics(&layout);
                            let max_scroll = (m.height - text_box.height()).max(0.0);
                            let scroll_y = self.capsule_text_scroll.clamp(0.0, max_scroll);
                            canvas.save();
                            canvas.clip_rect(text_box);
                            canvas.draw_text(
                                &layout,
                                Point::new(text_box.left + text_dx, text_box.top - scroll_y),
                                self.color(palette.fg, 0.95 * text_alpha),
                                fresh_tint,
                            );
                            canvas.restore();
                        }
                    }
                }
            }
            CapsulePhase::Thinking => {
                // 与桌面停靠气泡 1:1 对齐的纯扁平星芒核变 + 用户提问标题柔和呼吸与右缘羽化。
                let status_ease = ease_in_out_cubic(self.capsule_status_t.clamp(0.0, 1.0));
                let dy = (1.0 - status_ease) * 5.0;
                let a = opacity * status_ease;
                let cy = (rect.top + rect.bottom) * 0.5 + dy;
                let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
                paint::morph_spark_running(
                    canvas,
                    Point::new(rect.left + paint::BUBBLE_INDICATOR_X, cy),
                    16.0,
                    self.color(palette.accent_text, 0.95 * a),
                    elapsed,
                );
                let display = if trimmed.is_empty() {
                    self.capsule_think_label()
                } else {
                    trimmed
                };
                let pill_bg = if light {
                    Color::new(1.0, 1.0, 1.0, a)
                } else {
                    Color::new(palette.panel.0, palette.panel.1, palette.panel.2, a)
                };
                let fg = self.color(palette.fg, 0.92);
                let text_color = paint::loading_text_color(pill_bg, fg, a, elapsed);
                let text_left = rect.left + paint::BUBBLE_TEXT_LEFT;
                paint::label_feathered(
                    canvas,
                    display,
                    &paint::label_style(12.5, 400),
                    Rect::new(
                        text_left,
                        rect.top + dy,
                        (rect.right - 12.0).max(text_left + 8.0),
                        rect.bottom + dy,
                    ),
                    text_color,
                    pill_bg,
                    28.0,
                    0.0,
                    rect.top + 7.5 + dy,
                    rect.bottom - 7.5 + dy,
                    rect.right - 7.5,
                );
            }
        }
    }

    /// 飞行形变起止端绘制与 `AssistantDock` 像素一致的单行停靠气泡内容，实现 0 跳变无缝交接。
    fn draw_dock_bubble_contents<C: Canvas>(
        &self,
        canvas: &mut C,
        rect: Rect,
        title: &str,
        streaming: bool,
        error: bool,
        opacity: f32,
        dy: f32,
        now: Instant,
    ) {
        if opacity <= 0.01 {
            return;
        }
        let palette = self.palette();
        let cy = (rect.top + rect.bottom) * 0.5 + dy;
        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
        let indicator = Point::new(rect.left + paint::BUBBLE_INDICATOR_X, cy);
        if streaming {
            paint::morph_spark_running(
                canvas,
                indicator,
                16.0,
                self.color(palette.accent_text, opacity),
                elapsed,
            );
        } else if error {
            paint::morph_spark_error(canvas, indicator, self.color(palette.err, 1.0), opacity);
        } else {
            paint::morph_spark_done_read(canvas, indicator, self.color(palette.subtle, 1.0), opacity);
        }
        let label = if !title.trim().is_empty() {
            title.trim()
        } else if streaming {
            self.capsule_think_label()
        } else {
            self.look.locale.tr("新对话", "新對話", "New Chat")
        };
        let text_left = rect.left + paint::BUBBLE_TEXT_LEFT;
        let light = self.look.theme.tone == Tone::Light;
        let pill_bg = if light {
            Color::new(1.0, 1.0, 1.0, opacity)
        } else {
            Color::new(28.0 / 255.0, 29.0 / 255.0, 34.0 / 255.0, opacity)
        };
        let fg = self.color(palette.fg, 0.92);
        let text_color = if streaming {
            paint::loading_text_color(pill_bg, fg, opacity, elapsed)
        } else {
            paint::mix_color(pill_bg, fg, 0.72, opacity)
        };
        paint::label_feathered(
            canvas,
            label,
            &paint::label_style(12.5, 400),
            Rect::new(text_left, rect.top + dy, (rect.right - 12.0).max(text_left + 8.0), rect.bottom + dy),
            text_color,
            pill_bg,
            28.0,
            0.0,
            rect.top + 7.5 + dy,
            rect.bottom - 7.5 + dy,
            rect.right - 7.5,
        );
    }

    fn draw_card_contents<C: Canvas>(&self, canvas: &mut C, now: Instant, opacity: f32)
    where
        C::Text: TextEngine<Layout = L>,
    {
        if opacity <= 0.01 {
            return;
        }
        let palette = self.palette();
        if self.history_open {
            let (back, new_btn, pin, close) = history_header_buttons();
            self.icon_button(canvas, ID_HISTORY_BACK, &BACK_ICON, back, false, opacity);
            let title = if self.history_items.is_empty() {
                self.look.locale.tr("历史记录", "歷史紀錄", "History").to_string()
            } else {
                format!(
                    "{} · {}",
                    self.look.locale.tr("历史记录", "歷史紀錄", "History"),
                    self.history_items.len()
                )
            };
            paint::label(
                canvas,
                &title,
                &paint::label_style(13.5, 600),
                Rect::new(back.right + 6.0, 0.0, new_btn.left - 8.0, HEADER),
                self.color(palette.fg, 0.94 * opacity),
            );
            self.icon_button(canvas, ID_HISTORY_NEW, &PLUS_ICON, new_btn, false, opacity);
            self.icon_button(canvas, ID_PIN, &PIN_ICON, pin, self.view.pinned, opacity);
            self.icon_button(canvas, ID_CLOSE, &CLOSE_ICON, close, false, opacity);

            canvas.fill_rounded_rect(
                Rect::new(PAD_X, HEADER - 1.0, WIDTH - PAD_X, HEADER),
                0.0,
                self.color(palette.line, palette.line_alpha * 0.7 * opacity),
            );

            self.draw_history(canvas, opacity);
            if opacity > 0.95 {
                self.draw_tooltip(canvas);
            }
        } else {
            let dot_pos = Point::new(PAD_X + 3.5, HEADER * 0.5);
            let dot_color = if self.view.error.is_some() {
                self.color(palette.err, opacity)
            } else if self.view.streaming {
                let pulse = 0.55
                    + 0.45
                        * ((now.saturating_duration_since(self.epoch).as_secs_f32() * 3.5).sin()
                            * 0.5
                            + 0.5);
                self.color(palette.accent_text, pulse * opacity)
            } else if !self.view.text.is_empty() {
                self.color(palette.green, 0.92 * opacity)
            } else {
                self.color(palette.faint, 0.7 * opacity)
            };
            canvas.fill_circle(dot_pos, 3.5, dot_color);

            let (history, fold, pin, close) = header_buttons(self.view.can_fold);
            let title_left = PAD_X + 14.0;
            let title_max_w = self.header_title_max_w();
            let width_key = (title_max_w * 10.0).round() as i32;
            let title_color = self.color(palette.fg, 0.94 * opacity);
            let title_w = if let Some((_, _, layout, title_w)) = self
                .header_title_layout
                .as_ref()
                .filter(|(label, w, _, _)| label == &self.view.label && *w == width_key)
            {
                let rect = Rect::new(title_left, 0.0, title_left + *title_w + 4.0, HEADER);
                paint::draw_label_layout(canvas, layout, rect, title_color);
                *title_w
            } else {
                let title_style = paint::label_style(13.5, 600);
                let title_layout = canvas
                    .text()
                    .layout(&self.view.label, &title_style, title_max_w, HEADER);
                let raw_w = title_layout
                    .as_ref()
                    .map(|l| canvas.text().metrics(l).width)
                    .unwrap_or(48.0);
                let title_w = raw_w.min(title_max_w);
                let rect = Rect::new(title_left, 0.0, title_left + title_w + 4.0, HEADER);
                if raw_w <= rect.width() + 0.5 {
                    if let Some(layout) = &title_layout {
                        paint::draw_label_layout(canvas, layout, rect, title_color);
                    }
                } else {
                    paint::label(canvas, &self.view.label, &title_style, rect, title_color);
                }
                title_w
            };

            let mut badge_x = title_left + title_w + 8.0;
            if self.view.has_screen && self.view.vision_supported {
                self.draw_icon_sized(
                    canvas,
                    &SCREEN_ICON,
                    Rect::new(badge_x, 0.0, badge_x + 15.0, HEADER),
                    12.5,
                    self.color(palette.accent_text, 0.8 * opacity),
                );
                badge_x += 18.0;
            }
            if self.view.has_web && self.view.web_supported {
                self.draw_icon_sized(
                    canvas,
                    &GLOBE_ICON,
                    Rect::new(badge_x, 0.0, badge_x + 15.0, HEADER),
                    12.5,
                    self.color(palette.accent_text, 0.8 * opacity),
                );
            }

            if let Some(history) = history {
                self.icon_button(canvas, ID_HISTORY, &HISTORY_ICON, history, false, opacity);
            }
            if let Some(fold) = fold {
                self.icon_button(canvas, ID_FOLD, &FOLD_ICON, fold, false, opacity);
            }
            self.icon_button(canvas, ID_PIN, &PIN_ICON, pin, self.view.pinned, opacity);
            self.icon_button(canvas, ID_CLOSE, &CLOSE_ICON, close, false, opacity);

            if self.scroll.display_offset() > 1.0 {
                canvas.fill_rounded_rect(
                    Rect::new(PAD_X, HEADER - 1.0, WIDTH - PAD_X, HEADER),
                    0.0,
                    self.color(palette.line, palette.line_alpha * 0.7 * opacity),
                );
            }

            self.draw_body(canvas, now, opacity);
            self.draw_permission_bar(canvas, opacity);
            self.draw_composer(canvas, opacity);
            if opacity > 0.95 {
                self.draw_tooltip(canvas);
            }
        }
    }
}

impl<T: TextEngine> OverlayModel<T> for Answer<T::Layout>
where
    T::Layout: Clone,
{
    type Command = Command;
    type Action = AnswerAction;
    type Pointer = UiPointer<AnswerAction>;

    fn apply(&mut self, command: Command, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        let mut ops = Vec::new();
        if let (Some(switch), Command::Show { view, .. } | Command::Update(view)) =
            (self.switch_draft, &command)
        {
            if self.draft_session != view.session_id {
                switch(&self.draft_session, self.field.text(), &view.session_id);
                self.field.set_text("");
                self.draft_session.clone_from(&view.session_id);
            }
        }
        match command {
            Command::Show {
                view,
                pointer,
                work,
                focus,
                motion,
                dock_rect,
                open_history,
            } => {
                let from_capsule = self.visible && !self.exiting && self.capsule.is_some();
                let capsule_snapshot = if from_capsule {
                    Some((
                        self.bounds_for_capsule(),
                        self.capsule_rect().0,
                        self.capsule_current_geom(),
                        self.capsule_grow_left,
                        self.capsule.take(),
                    ))
                } else {
                    self.capsule = None;
                    None
                };
                self.capsule_grow_left = false;
                self.capsule_plus_fade = 1.0;
                self.capsule_taken_over_sent = true;
                self.capsule_outgoing = None;
                self.capsule_fresh = None;
                self.capsule_text_scroll = 0.0;
                self.capsule_wrap_layout = None;
                self.flight = None;
                let first = !self.visible || self.exiting;
                let switched = self.view.session_id != view.session_id;
                let fade_now = (from_capsule && view.streaming && !view.text.is_empty()).then_some(cx.now);
                self.view = view;
                self.last_text_len = self.view.text.len();
                self.copied = false;
                self.copied_at = None;
                self.exiting = false;
                self.enter_motion = motion;
                self.history_open = open_history;
                if open_history {
                    self.history_loading = true;
                    self.history_scroll = Scroll::default();
                }
                if first || switched || from_capsule {
                    self.earlier_open = true;
                    self.steps_open = false;
                    self.reasoning_open = false;
                    self.voice = None;
                    self.clear_body_selection();
                    self.scroll = Scroll::default();
                    self.follow_bottom = true;
                    self.area = Area::Field;
                }
                let mut sink = Vec::new();
                self.refresh(cx.text, fade_now, &mut sink);
                self.display_height = self.height;
                self.sync_rects_for_height(self.height);
                self.scroll.snap();
                self.history_scroll.snap();

                let scale = self.scale();
                if let Some((old_bounds, old_vis_rect, old_geom, was_grow_left, old_capsule)) =
                    capsule_snapshot
                {
                    if work.width > 0 && work.height > 0 {
                        self.work = work;
                    }
                    let old_vis_x = old_bounds.x + (old_vis_rect.left * scale).round() as i32;
                    let old_vis_y = old_bounds.y + (old_vis_rect.top * scale).round() as i32;
                    let from_px = PxRect::new(
                        old_vis_x,
                        old_vis_y,
                        (old_geom.w * scale).round().max(1.0) as i32,
                        (old_geom.h * scale).round().max(1.0) as i32,
                    );
                    let card_w = (WIDTH * scale).round() as i32;
                    self.x = if was_grow_left {
                        from_px.right() - card_w
                    } else {
                        old_vis_x
                    };
                    self.y = old_vis_y;
                    let to_px = self.bounds();
                    let extra_px = self
                        .view
                        .streaming
                        .then(|| self.bounds_for_height(MAX_HEIGHT));
                    let (stage_px, from_rect, to_rect) =
                        compute_flight_stage(from_px, to_px, extra_px, scale);
                    let (from_phase, from_text) = old_capsule
                        .unwrap_or((CapsulePhase::Thinking, self.capsule_think_label().into()));
                    self.flight = Some(FlightMorph {
                        kind: FlightKind::CapsuleToCard {
                            from_phase,
                            from_text,
                        },
                        stage_px,
                        from_rect,
                        from_radius: old_geom.r,
                        to_rect,
                        to_radius: RADIUS,
                        progress: 0.0,
                        duration_ms: MORPH_MS,
                        taken_over_sent: true,
                    });
                } else {
                    if first || motion != MotionKind::Appear || dock_rect.is_some() {
                        self.place(pointer, work);
                    }
                    if let Some(origin_px) = dock_rect.or_else(|| {
                        (motion != MotionKind::Appear).then(|| self.fallback_dock_pill_px(motion))
                    }) {
                        let to_px = self.bounds();
                        let extra_px = self
                            .view
                            .streaming
                            .then(|| self.bounds_for_height(MAX_HEIGHT));
                        let (stage_px, from_rect, to_rect) =
                            compute_flight_stage(origin_px, to_px, extra_px, scale);
                        self.flight = Some(FlightMorph {
                            kind: FlightKind::DockToCard {
                                bubble_title: self.view.label.clone(),
                                bubble_streaming: self.view.streaming,
                                bubble_error: self.view.error.is_some(),
                            },
                            stage_px,
                            from_rect,
                            from_radius: DOCK_PILL_RADIUS,
                            to_rect,
                            to_radius: RADIUS,
                            progress: 0.0,
                            duration_ms: MORPH_MS,
                            taken_over_sent: false,
                        });
                    }
                }
                self.visible = true;
                self.transition.show();
                if self.flight.is_some() {
                    // 物理飞行全程保持实感不透明度 1.0，交由飞行形变驱动一切位移与缩放。
                    self.transition.advance(1.0);
                }
                ops.extend([
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ]);
                if focus {
                    ops.push(WindowOp::Focus);
                }
                return ops;
            }
            Command::ShowCapsule {
                phase,
                text,
                pointer,
                work,
                anchor,
            } => {
                let scale = self.scale();
                let target = Self::measure_capsule_target(cx.text, phase, &text, self.look.locale);
                self.capsule = Some((phase, text));
                self.capsule_status_t = 1.0;
                self.capsule_outgoing = None;
                self.capsule_fresh = None;
                self.capsule_text_scroll = 0.0;
                self.capsule_wrap_layout = None;
                self.orb_wave_display = [0.22, 0.26, 0.30, 0.26, 0.22];
                self.flight = None;
                self.exiting = false;
                self.enter_motion = MotionKind::Appear;
                self.history_open = false;
                self.voice = None;
                self.hover = None;
                self.pressed = None;
                self.levels = [0.0; WAVE_BARS];
                match anchor {
                    CapsuleAnchor::CursorLeft => {
                        let offset = (CAPSULE_CURSOR_OFFSET * scale).round() as i32;
                        self.capsule_grow_left = false;
                        self.capsule_plus_fade = 1.0;
                        self.capsule_taken_over_sent = true;
                        self.set_capsule_target(target, true);
                        self.place((pointer.0 + offset, pointer.1 + offset), work);
                        self.visible = true;
                        self.transition.show();
                    }
                    CapsuleAnchor::DockAdd {
                        add_rect,
                        grow_left,
                    } => {
                        let add_w = (add_rect.width as f32 / scale).clamp(28.0, CAPSULE_ORB_SIZE);
                        let add_h = (add_rect.height as f32 / scale).clamp(28.0, CAPSULE_ORB_SIZE);
                        self.capsule_grow_left = grow_left;
                        self.capsule_from = CapsuleGeom {
                            w: add_w,
                            h: add_h,
                            r: add_w.min(add_h) * 0.5,
                        };
                        self.capsule_target = target;
                        self.capsule_t = 0.0;
                        self.capsule_plus_fade = 0.0;
                        self.capsule_taken_over_sent = false;
                        let anchor_x = if grow_left { add_rect.right() } else { add_rect.x };
                        self.place((anchor_x, add_rect.y), work);
                        self.visible = true;
                        self.transition.show();
                        // 原位直接从 `+` 按钮实感放大变形，不做垂直入场滑入。
                        self.transition.advance(1.0);
                    }
                }
                return vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ];
            }
            Command::UpdateCapsule { phase, text } => {
                let locale = self.look.locale;
                let think_label = self.capsule_think_label();
                if let Some((prev_phase, prev_text)) = &mut self.capsule {
                    let old_phase = *prev_phase;
                    let old_text = prev_text.clone();
                    let next_text = if phase == CapsulePhase::Thinking {
                        if text.trim().is_empty() {
                            think_label.to_string()
                        } else {
                            text
                        }
                    } else {
                        text
                    };
                    let changed_phase = old_phase != phase;
                    let changed_text = old_text != next_text;
                    if !changed_phase && !changed_text {
                        return Vec::new();
                    }
                    if changed_phase {
                        self.capsule_outgoing = Some((old_phase, old_text, 0.0));
                        self.capsule_fresh = None;
                        self.capsule_text_scroll = 0.0;
                        self.capsule_wrap_layout = None;
                        if phase == CapsulePhase::Thinking {
                            self.capsule_status_t = 0.0;
                        }
                    } else if phase == CapsulePhase::Listening {
                        let old_t = old_text.trim();
                        let new_t = next_text.trim();
                        if new_t.len() > old_t.len() {
                            let prefix = common_utf16_prefix_len(old_t, new_t);
                            self.capsule_fresh = Some((prefix, cx.now));
                        }
                    }
                    *prev_phase = phase;
                    *prev_text = next_text.clone();
                    let next = Self::measure_capsule_target(cx.text, phase, &next_text, locale);
                    self.set_capsule_target(next, false);
                    return vec![WindowOp::Redraw];
                }
                return Vec::new();
            }
            Command::Update(view) => {
                let text_grew = view.text.len() > self.last_text_len;
                let was_streaming = self.view.streaming;
                let switched = view.session_id != self.view.session_id;
                if view.text != self.view.text {
                    self.copied = false;
                    self.copied_at = None;
                }
                if switched {
                    self.earlier_open = true;
                    self.steps_open = false;
                    self.reasoning_open = false;
                    self.voice = None;
                    if self.switch_draft.is_none() {
                        self.field.set_text("");
                    }
                    self.clear_body_selection();
                    self.scroll = Scroll::default();
                    self.follow_bottom = true;
                } else if !was_streaming && view.streaming {
                    self.follow_bottom = true;
                }
                let fade_now = (!switched && text_grew && (view.streaming || was_streaming))
                    .then_some(cx.now);
                self.view = view;
                self.last_text_len = self.view.text.len();
                if self.visible {
                    self.refresh(cx.text, fade_now, &mut ops);
                    if switched {
                        self.scroll.snap();
                    }
                }
                return ops;
            }
            Command::SetHistory(items) => {
                self.history_items = items;
                self.history_layouts.clear();
                self.history_loading = false;
            }
            Command::Voice {
                active,
                text,
                hotkey,
            } => {
                self.voice = active.then_some((text, hotkey));
                if !active {
                    self.levels = [0.0; WAVE_BARS];
                }
            }
            Command::Level(level) => {
                self.levels.rotate_left(1);
                self.levels[WAVE_BARS - 1] = wave_scale(level);
                return vec![WindowOp::Redraw];
            }
            Command::Paste(text) => {
                self.field.insert(&text);
                self.area = Area::Field;
            }
            Command::RestoreDraft(text) => {
                if self.field.is_empty() {
                    self.field.set_text(&text);
                }
            }
            Command::FoldTo { target, motion } => {
                self.voice = None;
                self.hover = None;
                self.pressed = None;
                self.exiting = true;
                self.exit_motion = motion;
                if !self.visible {
                    self.exiting = false;
                    return vec![WindowOp::Action(AnswerAction::FoldLanded), WindowOp::Hide];
                }
                let scale = self.scale();
                let (from_px, from_radius) = if let Some(prev_flight) = &self.flight {
                    let (_, r) = prev_flight.current_rect();
                    (prev_flight.current_screen_rect(scale), r)
                } else if self.capsule.is_some() {
                    let old_bounds = self.bounds_for_capsule();
                    let (vis_rect, _) = self.capsule_rect();
                    let geom = self.capsule_current_geom();
                    let px = PxRect::new(
                        old_bounds.x + (vis_rect.left * scale).round() as i32,
                        old_bounds.y + (vis_rect.top * scale).round() as i32,
                        (geom.w * scale).round().max(1.0) as i32,
                        (geom.h * scale).round().max(1.0) as i32,
                    );
                    (px, geom.r)
                } else {
                    (self.bounds_for_height(self.display_height), RADIUS)
                };
                self.capsule = None;
                self.capsule_outgoing = None;
                let (stage_px, from_rect, to_rect) =
                    compute_flight_stage(from_px, target, None, scale);
                self.flight = Some(FlightMorph {
                    kind: FlightKind::CardToDock {
                        bubble_title: self.view.label.clone(),
                        bubble_streaming: self.view.streaming,
                        bubble_error: self.view.error.is_some(),
                    },
                    stage_px,
                    from_rect,
                    from_radius,
                    to_rect,
                    to_radius: DOCK_PILL_RADIUS,
                    progress: 0.0,
                    duration_ms: FOLD_MORPH_MS,
                    taken_over_sent: true,
                });
                self.transition.show();
                self.transition.advance(1.0);
                return vec![
                    WindowOp::SetInteractive(false),
                    WindowOp::SetBounds(stage_px),
                    WindowOp::Redraw,
                ];
            }
            Command::Hide(motion) => {
                self.voice = None;
                self.hover = None;
                self.pressed = None;
                self.exiting = true;
                self.exit_motion = motion;
                if self.visible && self.capsule.is_none() && motion != MotionKind::Appear {
                    let target = self.fallback_dock_pill_px(motion);
                    return self.apply(Command::FoldTo { target, motion }, cx);
                }
                self.flight = None;
                return if self.transition.hide() {
                    vec![WindowOp::SetInteractive(false), WindowOp::Redraw]
                } else {
                    self.release_hidden_resources();
                    vec![WindowOp::Hide]
                };
            }
        }
        if self.visible {
            self.refresh(cx.text, None, &mut ops);
        }
        ops
    }

    fn input(&mut self, input: UiInput, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        let mut ops = Vec::new();
        match input {
            UiInput::Hover(id) => self.hover = id,
            UiInput::Press(id) => self.pressed = id,
            UiInput::Click(id) => self.click(id, cx.now, &mut ops),
            UiInput::RightClick(_) => {
                if self.capsule.is_some() {
                    ops.push(WindowOp::Action(AnswerAction::CancelVoice));
                }
                return ops;
            }
            UiInput::PointPress { id, point } => {
                if self.history_open {
                    return ops;
                }
                let clicks = self.clicks.press(cx.now, point);
                match id {
                    ID_BODY => {
                        self.area = Area::Body;
                        let (target, local) = self.rich_target_at(point);
                        self.clear_body_selection();
                        self.active_rich_turn = target;
                        match target {
                            Some(idx) => {
                                if let Some(rich) = self.earlier_rich.get_mut(idx) {
                                    rich.press(cx.text, local, clicks);
                                }
                            }
                            None => self.rich.press(cx.text, local, clicks),
                        }
                    }
                    ID_FIELD => {
                        self.area = Area::Field;
                        self.clear_body_selection();
                        let local = Point::new(
                            point.x - self.field_text.left,
                            point.y - self.field_text.top,
                        );
                        match clicks {
                            1 => self.field.point(cx.text, local, false),
                            2 => self.field.select_word_at(cx.text, local),
                            _ => self.field.select_all(),
                        }
                    }
                    _ => {}
                }
            }
            UiInput::PointDrag { id, point } => match id {
                ID_BODY => {
                    if point.y < self.body.top {
                        self.follow_bottom = false;
                        self.scroll.scroll_by(point.y - self.body.top);
                    } else if point.y > self.body.bottom {
                        self.scroll.scroll_by(point.y - self.body.bottom);
                        if self.scroll.at_bottom() {
                            self.follow_bottom = true;
                        }
                    }
                    let local = self.point_for_rich_turn(self.active_rich_turn, point);
                    match self.active_rich_turn {
                        Some(idx) => {
                            if let Some(rich) = self.earlier_rich.get_mut(idx) {
                                rich.drag(cx.text, local);
                            }
                        }
                        None => self.rich.drag(cx.text, local),
                    }
                }
                ID_FIELD => {
                    let local = Point::new(
                        point.x - self.field_text.left,
                        point.y - self.field_text.top,
                    );
                    self.field.point(cx.text, local, true);
                }
                _ => return ops,
            },
            UiInput::PointRelease { id, point } => {
                if id == ID_BODY {
                    let local = self.point_for_rich_turn(self.active_rich_turn, point);
                    let opened = match self.active_rich_turn {
                        Some(idx) => self
                            .earlier_rich
                            .get_mut(idx)
                            .and_then(|rich| rich.release(local)),
                        None => self.rich.release(local),
                    };
                    if let Some(url) = opened {
                        ops.push(WindowOp::Action(AnswerAction::OpenLink(url)));
                    }
                }
            }
            UiInput::PointCancel { id } => {
                if id == ID_BODY {
                    match self.active_rich_turn {
                        Some(idx) => {
                            if let Some(rich) = self.earlier_rich.get_mut(idx) {
                                rich.cancel_press();
                            }
                        }
                        None => self.rich.cancel_press(),
                    }
                }
            }
        }
        self.refresh(cx.text, None, &mut ops);
        ops
    }

    fn key(&mut self, input: KeyInput, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        let mut ops = Vec::new();
        if let KeyInput::Down { key, modifiers } = &input {
            let body_selected = !self.history_open && self.area == Area::Body && self.body_has_selection();
            match key {
                Key::Escape if self.voice.is_some() => {
                    ops.push(WindowOp::Action(AnswerAction::CancelVoice));
                    return ops;
                }
                Key::Escape if self.history_open && (!self.view.is_blank || !self.view.text.is_empty()) => {
                    self.history_open = false;
                    self.hover = None;
                    self.refresh(cx.text, None, &mut ops);
                    return ops;
                }
                Key::Escape => {
                    ops.push(WindowOp::Action(AnswerAction::Close));
                    return ops;
                }
                Key::Letter('C') if modifiers.command && body_selected => {
                    if let Some(text) = self.body_selected_text() {
                        ops.push(WindowOp::Action(AnswerAction::Copy(text)));
                    }
                    return ops;
                }
                Key::Letter('A') if modifiers.command && !self.history_open && self.area == Area::Body => {
                    match self.active_rich_turn {
                        Some(idx) => {
                            if let Some(rich) = self.earlier_rich.get_mut(idx) {
                                rich.select_all();
                            }
                        }
                        None => self.rich.select_all(),
                    }
                    self.refresh(cx.text, None, &mut ops);
                    return ops;
                }
                Key::PageUp | Key::PageDown => {
                    let page = self.body.height() - BODY_LINE;
                    let delta = if *key == Key::PageUp { -page } else { page };
                    if self.history_open {
                        self.history_scroll.scroll_by(delta);
                    } else {
                        if delta < 0.0 {
                            self.follow_bottom = false;
                        }
                        self.scroll.scroll_by(delta);
                        if delta > 0.0 && self.scroll.at_bottom() {
                            self.follow_bottom = true;
                        }
                    }
                    ops.push(WindowOp::Redraw);
                    return ops;
                }
                _ => {}
            }
        }
        if self.history_open || self.voice.is_some() || !self.view.can_follow_up {
            return ops;
        }
        if !matches!(input, KeyInput::Down { .. }) {
            self.area = Area::Field;
            self.clear_body_selection();
        }
        match self.field.key(cx.text, input) {
            FieldEvent::None | FieldEvent::Unhandled(_) => return ops,
            FieldEvent::Changed => {}
            FieldEvent::Submit => self.send(&mut ops),
            FieldEvent::Copy(text) => ops.push(WindowOp::Action(AnswerAction::Copy(text))),
            FieldEvent::Paste => ops.push(WindowOp::Action(AnswerAction::Paste)),
        }
        self.refresh(cx.text, None, &mut ops);
        ops
    }

    fn wheel(&mut self, _: Point, lines: f32, _: &Cx<'_, T>) -> Ops<AnswerAction> {
        let scrolled = if self.history_open {
            self.history_scroll.scroll_by(-lines * (HISTORY_ROW_H * 0.6))
        } else {
            let delta = -lines * BODY_LINE;
            if delta < 0.0 {
                self.follow_bottom = false;
            }
            let moved = self.scroll.scroll_by(delta);
            if delta > 0.0 && self.scroll.at_bottom() {
                self.follow_bottom = true;
            }
            moved
        };
        if scrolled {
            vec![WindowOp::Redraw]
        } else {
            Vec::new()
        }
    }

    fn window_event(&mut self, event: WindowEvent, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        match event {
            WindowEvent::Moved { .. } => Vec::new(),
            WindowEvent::SystemDragEnded { bounds } => {
                let dpi_changed = cx.dpi != 0 && cx.dpi != self.dpi;
                if dpi_changed {
                    self.dpi = cx.dpi;
                }
                if cx.area.width > 0 && cx.area.height > 0 {
                    self.work = cx.area;
                }
                self.adopt_window_origin(bounds);
                let dragged = WindowOp::Action(AnswerAction::Dragged {
                    bounds: self.visual_screen_bounds(),
                    work: self.work,
                });
                if dpi_changed {
                    if self.capsule.is_none() {
                        self.relayout(cx.text, None);
                        self.display_height = self.height;
                        self.sync_rects_for_height(self.height);
                    }
                    return vec![
                        WindowOp::SetBounds(self.animated_bounds()),
                        WindowOp::Redraw,
                        dragged,
                    ];
                }
                vec![dragged]
            }
            WindowEvent::DpiChanged { dpi, suggested } => {
                if dpi == 0 || dpi == self.dpi {
                    return Vec::new();
                }
                self.dpi = dpi;
                if suggested.width > 0 && suggested.height > 0 {
                    self.adopt_window_origin(suggested);
                }
                self.relayout(cx.text, None);
                self.display_height = self.height;
                self.sync_rects_for_height(self.height);
                vec![WindowOp::SetBounds(self.animated_bounds()), WindowOp::Redraw]
            }
            WindowEvent::Focus(focused) => {
                self.focused = focused;
                vec![
                    WindowOp::Redraw,
                    WindowOp::Action(AnswerAction::Focused(focused)),
                ]
            }
            WindowEvent::AreaChanged => Vec::new(),
        }
    }
    fn set_look(&mut self, look: &Look) -> Ops<AnswerAction> {
        if self.look.locale != look.locale {
            self.locale_dirty = true;
        }
        self.look = *look;
        vec![WindowOp::Redraw]
    }
    fn on_frame(&mut self, dt: f32, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        let (_, finished) = self.transition.tick(cx.now);
        if self.capsule_t < 1.0 {
            self.capsule_t = (self.capsule_t + dt * 1000.0 / CAPSULE_MORPH_MS).min(1.0);
        }
        if self.capsule_status_t < 1.0 {
            self.capsule_status_t = (self.capsule_status_t + dt * 1000.0 / CAPSULE_STATUS_MS).min(1.0);
        }
        if let Some((_, _, progress)) = &mut self.capsule_outgoing {
            *progress = (*progress + dt * 1000.0 / CAPSULE_OUTGOING_MS).min(1.0);
            if *progress >= 1.0 {
                self.capsule_outgoing = None;
            }
        }
        if let Some((phase, text)) = &self.capsule {
            // 1:1 复刻悬浮球 5 柱声纹平滑响应（0.070s 时间常数），无声时保持轻微有机呼吸。
            let elapsed = cx.now.saturating_duration_since(self.epoch).as_secs_f32();
            let k = 1.0 - (-dt.clamp(0.0, 0.1) / CAPSULE_WAVE_SMOOTH_S).exp();
            for i in 0..5 {
                let sample = self.levels[WAVE_BARS - 5 + i];
                let idle = 0.20 + 0.12 * (elapsed * 4.4 + i as f32 * 0.85).sin().abs();
                let target = sample.max(idle).clamp(0.0, 1.0);
                self.orb_wave_display[i] += (target - self.orb_wave_display[i]) * k;
            }
            if *phase == CapsulePhase::Listening {
                let (rect, _) = self.capsule_rect();
                if rect.height() > CAPSULE_ORB_SIZE + 4.0 {
                    let text_box_w = (rect.width() - 62.0).max(40.0);
                    let text_box_h = (rect.height() - 24.0).max(20.0);
                    let trimmed = text.trim();
                    let width_key = (text_box_w * 10.0).round() as i32;
                    let cache_hit = self.capsule_wrap_layout.as_ref().is_some_and(
                        |(cached_text, cached_w, _, _)| {
                            cached_text == trimmed && *cached_w == width_key
                        },
                    );
                    if !cache_hit {
                        let wrap_style = style(13.5, 21.0, 500);
                        self.capsule_wrap_layout = cx
                            .text
                            .layout(trimmed, &wrap_style, text_box_w, f32::MAX)
                            .map(|layout| {
                                let h = cx.text.metrics(&layout).height;
                                (trimmed.to_string(), width_key, layout, h)
                            });
                    }
                    let target_scroll = self
                        .capsule_wrap_layout
                        .as_ref()
                        .map(|(_, _, _, h)| (*h - text_box_h).max(0.0))
                        .unwrap_or(0.0);
                    let (next_s, _) = approach(self.capsule_text_scroll, target_scroll, dt, 16.0, 0.25);
                    self.capsule_text_scroll = next_s;
                } else {
                    self.capsule_text_scroll = 0.0;
                }
            }
        }
        if self.capsule_fresh.is_some_and(|(_, at)| {
            cx.now.saturating_duration_since(at).as_secs_f32() * 1000.0 >= CAPSULE_TEXT_FADE_MS
        }) {
            self.capsule_fresh = None;
        }

        // 平滑惯性滚动：正文与历史列表的显示偏移均按指数阻尼追随目标偏移。
        self.scroll.tick(dt);
        self.history_scroll.tick(dt);

        let mut extra_ops: Ops<AnswerAction> = Vec::new();
        if self.capsule.is_some() && !self.capsule_taken_over_sent {
            self.capsule_taken_over_sent = true;
            extra_ops.push(WindowOp::Action(AnswerAction::CapsuleTakenOver));
        }
        if self.capsule_plus_fade < 1.0 {
            self.capsule_plus_fade = (self.capsule_plus_fade + dt * 1000.0 / 260.0).min(1.0);
        }
        if let Some(flight) = &mut self.flight {
            if !flight.taken_over_sent {
                flight.taken_over_sent = true;
                extra_ops.push(WindowOp::Action(AnswerAction::ExpandTakenOver));
            }
            flight.progress = (flight.progress + dt * 1000.0 / flight.duration_ms).min(1.0);
            if flight.progress >= 1.0 {
                let was_fold = flight.is_fold();
                self.flight = None;
                if was_fold {
                    self.release_hidden_resources();
                    self.transition = Transition::new(false);
                    extra_ops.push(WindowOp::Action(AnswerAction::FoldLanded));
                    extra_ops.push(WindowOp::Hide);
                    return extra_ops;
                }
                extra_ops.push(WindowOp::SetBounds(self.bounds()));
                extra_ops.push(WindowOp::Redraw);
                return extra_ops;
            }
        }
        if let Some(at) = self.copied_at {
            if cx.now.saturating_duration_since(at) >= Duration::from_millis(COPIED_FEEDBACK_MS) {
                self.copied = false;
                self.copied_at = None;
            }
        }
        if self.capsule.is_none() && !self.is_folding_to_dock() {
            let (next_h, _) = approach(self.display_height, self.height, dt, 22.0, 0.5);
            if (next_h - self.display_height).abs() > 0.01 {
                self.display_height = next_h;
                self.sync_rects_for_height(self.display_height);
            }
        }
        let mut ops = extra_ops;
        if finished && self.transition.is_fully_hidden() && !self.is_folding_to_dock() {
            self.release_hidden_resources();
            ops.push(WindowOp::Hide);
            return ops;
        }
        ops.push(WindowOp::Redraw);
        ops
    }
    fn wants_frames(&self, now: Instant) -> bool {
        let height_animating =
            self.capsule.is_none() && !self.is_folding_to_dock() && (self.display_height - self.height).abs() > 0.5;
        let capsule_animating = self.capsule_t < 0.999
            || self.capsule_status_t < 0.999
            || self.capsule_outgoing.is_some()
            || self.capsule_text_fading(now);
        let scroll_animating = self.scroll.is_animating() || self.history_scroll.is_animating();
        let text_fading = self.rich.is_fading(now);
        self.transition.is_animating()
            || self.flight.is_some()
            || (self.visible
                && (self.capsule.is_some()
                    || capsule_animating
                    || scroll_animating
                    || text_fading
                    || self.view.streaming
                    || height_animating))
    }
    fn next_wakeup(&self, _: Instant) -> Option<Instant> {
        self.visible
            .then(|| self.copied_at.map(|at| at + Duration::from_millis(COPIED_FEEDBACK_MS)))
            .flatten()
    }
    fn is_static_transition(&self) -> bool {
        if self.flight.is_some() || self.capsule.is_some() {
            return false;
        }
        if self.exiting {
            return true;
        }
        self.transition.is_animating()
            && !self.view.streaming
            && self.copied_at.is_none()
            && self.voice.is_none()
            && !self.scroll.is_animating()
            && !self.history_scroll.is_animating()
            && (self.display_height - self.height).abs() <= 0.5
    }
    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        if self.locale_dirty {
            self.locale_dirty = false;
            self.relayout(cx.text, None);
        }
        let alpha = if self.flight.is_some() {
            // 物理形变飞行全程实感不透明，禁止半途假淡出。
            1.0
        } else {
            self.transition.visual()
        };
        self.visible.then(|| FrameSpec {
            bounds: self.animated_bounds(),
            dpi: self.dpi,
            alpha,
        })
    }
    fn draw<C: Canvas<Text = T>>(&self, canvas: &mut C, now: Instant) {
        if let Some((phase, text)) = &self.capsule {
            self.draw_capsule(canvas, *phase, text, now);
            return;
        }
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;

        if let Some(flight) = &self.flight {
            let (panel, radius) = flight.current_rect();
            let m = ease_in_out_cubic(flight.progress.clamp(0.0, 1.0));
            // 起止阴影平滑过渡：与挂起气泡阴影 1:1 匹配，与落定卡片无缝衔接不突跳。
            let shadow_alpha = if flight.is_fold() {
                ease_in_out_cubic((m / 0.55).clamp(0.0, 1.0))
            } else {
                1.0 - ease_in_out_cubic(((m - 0.45) / 0.55).clamp(0.0, 1.0))
            };
            if shadow_alpha > 0.01 {
                paint::soft_rounded_shadow(canvas, panel, radius, light, shadow_alpha, 0.0);
            }
            canvas.fill_rounded_rect(panel, radius, self.color(palette.panel, palette.panel_alpha));
            canvas.stroke_rounded_rect(
                Rect::new(panel.left + 0.5, panel.top + 0.5, panel.right - 0.5, panel.bottom - 0.5),
                (radius - 0.5).max(0.0),
                self.color(palette.border, palette.border_alpha),
                Stroke::plain(1.0),
            );

            canvas.save();
            canvas.clip_rect(panel);
            match &flight.kind {
                FlightKind::CapsuleToCard {
                    from_phase,
                    from_text,
                } => {
                    let out_p = (m / 0.36).clamp(0.0, 1.0);
                    let out_alpha = 1.0 - ease_in_out_cubic(out_p);
                    if out_alpha > 0.01 {
                        let shifted = moved(panel, 0.0, -4.0 * out_p);
                        self.draw_capsule_contents(
                            canvas, shifted, *from_phase, from_text, out_alpha, false, now,
                        );
                    }
                    let in_p = ((m - 0.16) / 0.74).clamp(0.0, 1.0);
                    let in_alpha = ease_out_cubic(in_p);
                    if in_alpha > 0.01 {
                        let in_dy = (1.0 - in_alpha) * 10.0;
                        canvas.save();
                        canvas.concat_transform(Transform {
                            scale: 1.0,
                            dx: panel.left,
                            dy: panel.top + in_dy,
                        });
                        self.draw_card_contents(canvas, now, in_alpha);
                        canvas.restore();
                    }
                }
                FlightKind::DockToCard {
                    bubble_title,
                    bubble_streaming,
                    bubble_error,
                } => {
                    let out_p = (m / 0.36).clamp(0.0, 1.0);
                    let out_alpha = 1.0 - ease_in_out_cubic(out_p);
                    if out_alpha > 0.01 {
                        self.draw_dock_bubble_contents(
                            canvas,
                            panel,
                            bubble_title,
                            *bubble_streaming,
                            *bubble_error,
                            out_alpha,
                            -4.0 * out_p,
                            now,
                        );
                    }
                    let in_p = ((m - 0.16) / 0.74).clamp(0.0, 1.0);
                    let in_alpha = ease_out_cubic(in_p);
                    if in_alpha > 0.01 {
                        let in_dy = (1.0 - in_alpha) * 10.0;
                        canvas.save();
                        canvas.concat_transform(Transform {
                            scale: 1.0,
                            dx: panel.left,
                            dy: panel.top + in_dy,
                        });
                        self.draw_card_contents(canvas, now, in_alpha);
                        canvas.restore();
                    }
                }
                FlightKind::CardToDock {
                    bubble_title,
                    bubble_streaming,
                    bubble_error,
                } => {
                    let out_p = (m / 0.42).clamp(0.0, 1.0);
                    let card_alpha = 1.0 - ease_in_out_cubic(out_p);
                    if card_alpha > 0.01 {
                        let out_dy = -6.0 * ease_in_out_cubic(out_p);
                        canvas.save();
                        canvas.concat_transform(Transform {
                            scale: 1.0,
                            dx: panel.left,
                            dy: panel.top + out_dy,
                        });
                        self.draw_card_contents(canvas, now, card_alpha);
                        canvas.restore();
                    }
                    let in_p = ((m - 0.38) / 0.56).clamp(0.0, 1.0);
                    let bubble_alpha = ease_out_cubic(in_p);
                    if bubble_alpha > 0.01 {
                        let in_dy = (1.0 - bubble_alpha) * 4.0;
                        self.draw_dock_bubble_contents(
                            canvas,
                            panel,
                            bubble_title,
                            *bubble_streaming,
                            *bubble_error,
                            bubble_alpha,
                            in_dy,
                            now,
                        );
                    }
                }
            }
            canvas.restore();
            return;
        }

        let panel = Rect::new(0.0, 0.0, WIDTH, self.display_height);
        canvas.fill_rounded_rect(panel, RADIUS, self.color(palette.panel, palette.panel_alpha));
        canvas.stroke_rounded_rect(
            Rect::new(panel.left + 0.5, panel.top + 0.5, panel.right - 0.5, panel.bottom - 0.5),
            (RADIUS - 0.5).max(0.0),
            self.color(palette.border, palette.border_alpha),
            Stroke::plain(1.0),
        );
        self.draw_card_contents(canvas, now, 1.0);
    }
    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        if !self.visible || self.flight.is_some() {
            return map;
        }
        if self.capsule.is_some() {
            let (rect, _) = self.capsule_rect();
            map.push(ID_CAPSULE, rect, HitKind::DraggableButton);
            map.set_hover(self.hover);
            return map;
        }
        map.push(ID_DRAG, Rect::new(0.0, 0.0, WIDTH, HEADER), HitKind::Drag);
        if self.history_open {
            let (back, new_btn, pin, close) = history_header_buttons();
            map.push(ID_HISTORY_BACK, back, HitKind::Button);
            map.push(ID_HISTORY_NEW, new_btn, HitKind::Button);
            map.push(ID_PIN, pin, HitKind::Button);
            map.push(ID_CLOSE, close, HitKind::Button);
            let origin_y = self.body.top - self.snapped_scroll_y(&self.history_scroll);
            let mut added = 0usize;
            for idx in 0..self.history_items.len() {
                if added >= MAX_HISTORY_VISIBLE_HITS {
                    break;
                }
                let raw = self.history_item_rect(idx);
                let r = moved(raw, PAD_X, origin_y);
                if let Some(clipped) = intersect(r, self.body) {
                    map.push(ID_HISTORY_ITEM_BASE + idx as u16, clipped, HitKind::Button);
                    added += 1;
                }
            }
            map.set_hover(self.hover);
            return map;
        }

        let (history, fold, pin, close) = header_buttons(self.view.can_fold);
        if let Some(history) = history {
            map.push(ID_HISTORY, history, HitKind::Button);
        }
        if let Some(fold) = fold {
            map.push(ID_FOLD, fold, HitKind::Button);
        }
        map.push(ID_PIN, pin, HitKind::Button);
        map.push(ID_CLOSE, close, HitKind::Button);
        map.push(ID_BODY, self.body, HitKind::Text);
        // 为可视区内的正文与前序轮次链接登记 TextLink 命中区（预留至少 24 槽给操作按钮与输入区），
        // 让悬停时展示手型光标同时不阻断跨区文字拖选。
        let scroll_y = self.snapped_scroll_y(&self.scroll);
        let origin_y = self.body.top - scroll_y;
        let visible = (scroll_y, scroll_y + self.body.height());
        let mut push_rich_links = |rich: &RichText<T::Layout>, top: f32| {
            for r in rich.visible_link_rects((visible.0 - top, visible.1 - top)) {
                if map.remaining() <= 24 {
                    break;
                }
                let screen = moved(r, PAD_X, origin_y + top);
                if let Some(clipped) = intersect(screen, self.body) {
                    map.push(ID_BODY, clipped, HitKind::TextLink);
                }
            }
        };
        if self.earlier_open {
            for ((_, _, answer_top), rich) in self.content.earlier.iter().zip(&self.earlier_rich) {
                push_rich_links(rich, *answer_top);
            }
        }
        push_rich_links(&self.rich, self.content.answer_top);
        let content = &self.content;
        for (id, rect) in [
            (ID_EARLIER, content.earlier_row),
            (ID_STEPS, content.steps_summary),
            (ID_REASONING, content.reasoning_row),
            (ID_TTS, content.tts),
            (ID_COPY, content.copy),
            (ID_INSERT, content.insert),
            (ID_REGENERATE, content.regenerate),
        ] {
            if let Some(rect) = self.on_screen(rect) {
                map.push(id, rect, HitKind::Button);
            }
        }
        for (idx, (chip, _, _, _)) in content.citations.iter().enumerate() {
            if let Some(rect) = self.on_screen(*chip) {
                map.push(ID_CITATION_BASE + idx as u16, rect, HitKind::Button);
            }
        }
        if self.view.pending_permission.is_some() && self.perm_bar.height() > 0.0 {
            let (deny, allow) = self.permission_buttons();
            map.push(ID_PERM_DENY, deny, HitKind::Button);
            map.push(ID_PERM_ALLOW, allow, HitKind::Button);
        }
        if self.voice.is_some() {
            map.push(ID_STRIP, self.composer, HitKind::Button);
        } else if self.view.can_follow_up {
            map.push(ID_FIELD, self.composer, HitKind::Text);
            if self.show_composer_toggles() {
                map.push(ID_TOGGLE_SCREEN, self.toggle_screen_rect(), HitKind::Button);
                map.push(ID_TOGGLE_WEB, self.toggle_web_rect(), HitKind::Button);
            }
            map.push(ID_MIC, self.mic_button(), HitKind::Button);
            map.push(ID_SEND, self.send_button(), HitKind::Button);
        }
        map.set_hover(self.hover);
        map.set_caret(self.ime_caret.filter(|_| self.focused));
        map
    }
    fn glass(&self) -> Vec<Shape> {
        // 回答窗与胶囊为实底不透明表面，无需窗后模糊玻璃。
        Vec::new()
    }
}

fn header_buttons(can_fold: bool) -> (Option<Rect>, Option<Rect>, Rect, Rect) {
    let top = (HEADER - BUTTON) / 2.0;
    let close = Rect::new(WIDTH - 10.0 - BUTTON, top, WIDTH - 10.0, top + BUTTON);
    let pin = moved(close, -BUTTON - 2.0, 0.0);
    let fold = can_fold.then(|| moved(pin, -BUTTON - 2.0, 0.0));
    let history = fold.map(|f| moved(f, -BUTTON - 2.0, 0.0));
    (history, fold, pin, close)
}

fn history_header_buttons() -> (Rect, Rect, Rect, Rect) {
    let top = (HEADER - BUTTON) / 2.0;
    let back = Rect::new(PAD_X - 4.0, top, PAD_X - 4.0 + BUTTON, top + BUTTON);
    let close = Rect::new(WIDTH - 10.0 - BUTTON, top, WIDTH - 10.0, top + BUTTON);
    let pin = moved(close, -BUTTON - 2.0, 0.0);
    let new_btn = moved(pin, -BUTTON - 2.0, 0.0);
    (back, new_btn, pin, close)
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
    fn view(text: &str) -> AnswerView {
        AnswerView {
            session_id: "s1".into(),
            label: "解释".into(),
            text: text.into(),
            hotkey: Some("右 Alt".into()),
            can_follow_up: true,
            can_fold: true,
            vision_supported: true,
            web_supported: true,
            tts_supported: true,
            ..AnswerView::default()
        }
    }
    fn shown(text: &str, pointer: (i32, i32)) -> (Answer<Rc<FakeLayout>>, Ops<AnswerAction>) {
        let mut model = Answer::new(96, &Look::WINDOWS_LEGACY);
        let ops = model.apply(
            Command::Show {
                view: view(text),
                pointer,
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        // 推进过渡到静止态，便于几何断言验证落定后的最终位置。
        model.transition.advance(1.0);
        (model, ops)
    }
    fn bounds(ops: &Ops<AnswerAction>) -> Option<PxRect> {
        ops.iter().rev().find_map(|op| match op {
            WindowOp::SetBounds(b) => Some(*b),
            _ => None,
        })
    }
    fn actions(ops: Ops<AnswerAction>) -> Vec<AnswerAction> {
        ops.into_iter()
            .filter_map(|op| match op {
                WindowOp::Action(a) => Some(a),
                _ => None,
            })
            .collect()
    }
    fn key(model: &mut Answer<Rc<FakeLayout>>, input: KeyInput) -> Vec<AnswerAction> {
        actions(model.key(input, &cx(&FakeText)))
    }
    fn down(key: Key, command: bool) -> KeyInput {
        KeyInput::Down {
            key,
            modifiers: Modifiers {
                command,
                ..Modifiers::default()
            },
        }
    }

    #[test]
    fn top_left_follows_the_pointer_takes_focus_and_grows_downwards_up_to_a_limit() {
        let (mut model, ops) = shown("短", (300, 200));
        let first = model.bounds();
        assert_eq!((first.x, first.y, first.width), (300, 200, 520));
        assert!(ops.contains(&WindowOp::Focus));
        let ops = model.apply(
            Command::Update(view(&"很长的回答。".repeat(400))),
            &cx(&FakeText),
        );
        let grown = bounds(&ops).unwrap();
        assert_eq!((grown.y, grown.height), (200, MAX_HEIGHT as i32));
        assert!(model.scroll.overflows());
    }

    #[test]
    fn near_the_edges_it_moves_only_as_far_as_needed_to_stay_on_screen() {
        let (mut model, _) = shown("短", (1800, 900));
        let first = model.bounds();
        assert_eq!(first.x + first.width, 1920 - 12);
        assert_eq!(first.y, 900.min(1040 - 12 - first.height));
        let grown = bounds(&model.apply(
            Command::Update(view(&"回答。".repeat(200))),
            &cx(&FakeText),
        ))
        .unwrap();
        assert_eq!(grown.y + grown.height, 1040 - 12);
        assert!(grown.height > first.height);
    }

    #[test]
    fn folded_draft_belongs_to_its_session_after_layout_is_released() {
        let mut model = Answer::new(96, &Look::WINDOWS_LEGACY)
            .with_draft_switch(|old, text, next| {
                if !old.is_empty() {
                    assert_eq!((old, text, next), ("s1", "暂存", "s2"));
                }
            });
        let show = |id: &str| Command::Show {
            view: AnswerView { session_id: id.into(), ..view("答") },
            pointer: (0, 0), work: WORK, focus: true, motion: MotionKind::Appear,
            dock_rect: None, open_history: false,
        };
        model.apply(show("s1"), &cx(&FakeText));
        key(&mut model, KeyInput::Text("暂存".into()));
        model.release_hidden_resources();
        model.apply(show("s1"), &cx(&FakeText));
        assert_eq!(model.field.text(), "暂存");
        model.apply(show("s2"), &cx(&FakeText));
        assert!(model.field.is_empty());
    }

    #[test]
    fn enter_sends_prompt_and_allows_mid_flight_steering_while_streaming() {
        let (mut model, _) = shown("答", (0, 0));
        key(&mut model, KeyInput::Text(" 再详细点 ".into()));
        assert_eq!(
            key(&mut model, down(Key::Enter, false)),
            vec![AnswerAction::Send("再详细点".into())]
        );
        assert!(model.field.is_empty());

        let mut no_context = view("答");
        no_context.can_follow_up = false;
        model.apply(Command::Update(no_context), &cx(&FakeText));
        key(&mut model, KeyInput::Text("译".into()));
        assert!(model.field.is_empty());

        let mut streaming = view("");
        streaming.streaming = true;
        model.apply(Command::Update(streaming), &cx(&FakeText));
        key(&mut model, KeyInput::Text(" 只看前三条 ".into()));
        assert_eq!(
            key(&mut model, down(Key::Enter, false)),
            vec![AnswerAction::Send("只看前三条".into())]
        );
        assert!(model.field.is_empty());
    }

    #[test]
    fn fold_tts_screen_web_and_citation_clicks_emit_expected_actions() {
        let mut v = view("参考文档内容");
        v.citations = vec![Citation {
            title: "DeepSeek Docs".into(),
            host: "api-docs.deepseek.com".into(),
            url: "https://api-docs.deepseek.com/".into(),
        }];
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (100, 100),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert_eq!(
            actions(model.input(UiInput::Click(ID_FOLD), &cx(&FakeText))),
            vec![AnswerAction::Fold]
        );
        assert_eq!(
            actions(model.input(UiInput::Click(ID_TTS), &cx(&FakeText))),
            vec![AnswerAction::ToggleTts]
        );
        assert_eq!(
            actions(model.input(UiInput::Click(ID_TOGGLE_SCREEN), &cx(&FakeText))),
            vec![AnswerAction::ToggleScreen]
        );
        assert_eq!(
            actions(model.input(UiInput::Click(ID_TOGGLE_WEB), &cx(&FakeText))),
            vec![AnswerAction::ToggleWeb]
        );
        assert_eq!(
            actions(model.input(UiInput::Click(ID_CITATION_BASE), &cx(&FakeText))),
            vec![AnswerAction::OpenLink("https://api-docs.deepseek.com/".into())]
        );
    }

    #[test]
    fn history_toggle_lists_and_selects_past_entries() {
        let (mut model, _) = shown("当前回答", (200, 200));
        assert_eq!(
            actions(model.input(UiInput::Click(ID_HISTORY), &cx(&FakeText))),
            vec![AnswerAction::OpenHistory]
        );
        assert!(model.history_open);
        model.apply(
            Command::SetHistory(vec![
                HistoryItem {
                    id: "h-1".into(),
                    title: "郭帆的生日是啥时候？".into(),
                    preview: "1980 年 12 月 15 日".into(),
                    time_label: "刚刚".into(),
                },
                HistoryItem {
                    id: "h-2".into(),
                    title: "Rust async 取消安全".into(),
                    preview: "drop future 时的状态一致性".into(),
                    time_label: "10 分钟前".into(),
                },
            ]),
            &cx(&FakeText),
        );
        let map = OverlayModel::<FakeText>::hit(&model);
        assert!(map.at((40, 60)).is_some());
        assert_eq!(
            actions(model.input(UiInput::Click(ID_HISTORY_ITEM_BASE), &cx(&FakeText))),
            vec![AnswerAction::SelectHistory("h-1".into())]
        );
        assert!(!model.history_open);
    }

    #[test]
    fn dock_expand_and_fold_fly_between_exact_pill_and_card_rects() {
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let dock_pill = PxRect::new(1678, 420, 212, 38);
        model.apply(
            Command::Show {
                view: view("内容"),
                pointer: (900, 300),
                work: WORK,
                focus: true,
                motion: MotionKind::RightDock,
                dock_rect: Some(dock_pill),
                open_history: false,
            },
            &cx(&FakeText),
        );
        // 展开起点严格对齐来源停靠气泡像素坐标，且飞行全程 alpha = 1.0。
        let start_screen = model.flight.as_ref().unwrap().current_screen_rect(1.0);
        assert_eq!(start_screen, dock_pill);
        let stage = model.animated_bounds();
        assert_eq!(model.prepare_frame(&cx(&FakeText)).unwrap().alpha, 1.0);

        model.on_frame(0.20, &cx(&FakeText));
        // 飞行中舞台窗口尺寸锁定不变，防止重建 SwapChain。
        assert_eq!(model.animated_bounds(), stage);
        let landing_ops = model.on_frame(0.25, &cx(&FakeText));
        assert!(model.flight.is_none());
        assert_eq!(bounds(&landing_ops), Some(model.bounds()));

        // 挂起到具体目标气泡槽位：从当前卡片飞到目标像素矩形，落位时发出 FoldLanded + Hide。
        let target_pill = PxRect::new(1678, 466, 212, 38);
        model.apply(
            Command::FoldTo {
                target: target_pill,
                motion: MotionKind::RightDock,
            },
            &cx(&FakeText),
        );
        assert!(model.is_folding_to_dock());
        assert_eq!(model.prepare_frame(&cx(&FakeText)).unwrap().alpha, 1.0);
        let mid_ops = model.on_frame(0.18, &cx(&FakeText));
        assert!(mid_ops.contains(&WindowOp::Redraw));
        assert!(model.visible);
        let mid_rect = model.flight.as_ref().unwrap().current_screen_rect(1.0);
        assert!(mid_rect.x > 900 && mid_rect.x < target_pill.x);

        let end_ops = model.on_frame(0.25, &cx(&FakeText));
        assert!(!model.visible);
        assert!(end_ops.contains(&WindowOp::Action(AnswerAction::FoldLanded)));
        assert!(end_ops.contains(&WindowOp::Hide));
    }

    #[test]
    fn smooth_scroll_interpolates_display_offset_toward_target() {
        let (mut model, _) = shown(&"很长的段落内容。\n\n".repeat(40), (100, 100));
        assert!(model.scroll.overflows());
        assert_eq!(model.scroll.display_offset(), 0.0);

        model.wheel(Point::new(PAD_X + 10.0, HEADER + 20.0), -3.0, &cx(&FakeText));
        let target = model.scroll.offset();
        assert!(target > 20.0);
        // 滚轮瞬间显示偏移尚未跳变，由帧循环平滑追随。
        assert_eq!(model.scroll.display_offset(), 0.0);
        assert!(OverlayModel::<FakeText>::wants_frames(&model, Instant::now()));

        model.on_frame(0.016, &cx(&FakeText));
        let mid = model.scroll.display_offset();
        assert!(mid > 0.0 && mid < target);
        for _ in 0..40 {
            model.on_frame(0.016, &cx(&FakeText));
        }
        assert!((model.scroll.display_offset() - target).abs() < 0.3);
    }

    #[test]
    fn single_turn_question_matching_header_is_not_duplicated_in_body() {
        let mut v = view("回答正文");
        v.label = "郭帆的生日是啥时候?".into();
        v.question = Some("郭帆的生日是啥时候?".into());
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (200, 200),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.content.question.is_none());
    }

    #[test]
    fn escape_cancels_voice_first_then_closes() {
        let (mut model, _) = shown("答", (0, 0));
        model.apply(
            Command::Voice {
                active: true,
                text: String::new(),
                hotkey: true,
            },
            &cx(&FakeText),
        );
        assert_eq!(
            key(&mut model, down(Key::Escape, false)),
            vec![AnswerAction::CancelVoice]
        );
        model.apply(
            Command::Voice {
                active: false,
                text: String::new(),
                hotkey: true,
            },
            &cx(&FakeText),
        );
        assert_eq!(
            key(&mut model, down(Key::Escape, false)),
            vec![AnswerAction::Close]
        );
    }

    #[test]
    fn copy_shortcut_takes_the_answer_selection_after_selecting_in_the_body() {
        let (mut model, _) = shown("可以复制的回答", (0, 0));
        let body = Point::new(PAD_X + 1.0, HEADER + 5.0);
        model.input(
            UiInput::PointPress {
                id: ID_BODY,
                point: body,
            },
            &cx(&FakeText),
        );
        key(&mut model, down(Key::Letter('A'), true));
        assert_eq!(
            key(&mut model, down(Key::Letter('C'), true)),
            vec![AnswerAction::Copy("可以复制的回答".into())]
        );
    }

    #[test]
    fn full_featured_view_fits_inside_hit_map_without_panicking() {
        let mut v = view("完整回答内容，带历史、步骤、思考、动作栏和 3 条来源。");
        v.earlier = vec![Turn {
            question: "第一轮".into(),
            answer: "第一轮回答".into(),
        }];
        v.steps = vec![AnswerStep {
            label: "联网检索与分析".into(),
            state: StepState::Done,
        }];
        v.reasoning = "思考过程片段".into();
        v.can_insert = true;
        v.citations = vec![
            Citation { title: "A".into(), host: "a.example.com".into(), url: "https://a.example.com".into() },
            Citation { title: "B".into(), host: "b.example.com".into(), url: "https://b.example.com".into() },
            Citation { title: "C".into(), host: "c.example.com".into(), url: "https://c.example.com".into() },
        ];
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (100, 100),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        let _map = OverlayModel::<FakeText>::hit(&model);
    }

    #[test]
    fn focus_changes_are_reported_and_the_ime_caret_is_published_only_while_focused() {
        let (mut model, _) = shown("答", (0, 0));
        assert_eq!(
            actions(model.window_event(WindowEvent::Focus(true), &cx(&FakeText))),
            vec![AnswerAction::Focused(true)]
        );
        key(&mut model, KeyInput::Text("问".into()));
        let caret = OverlayModel::<FakeText>::hit(&model).caret().unwrap();
        assert!(model
            .field_text
            .contains(Point::new(caret.left, caret.top + 1.0)));
        model.window_event(WindowEvent::Focus(false), &cx(&FakeText));
        assert_eq!(OverlayModel::<FakeText>::hit(&model).caret(), None);
    }

    #[test]
    fn cursor_capsule_interactions_and_in_place_morph_into_full_card() {
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let ops = model.apply(
            Command::ShowCapsule {
                phase: CapsulePhase::Listening,
                text: String::new(),
                pointer: (300, 200),
                work: WORK,
                anchor: CapsuleAnchor::CursorLeft,
            },
            &cx(&FakeText),
        );
        assert!(ops.iter().any(|op| matches!(
            op,
            WindowOp::SetBounds(b)
                if b.width == CAPSULE_STAGE_WIDTH as i32 && b.height == CAPSULE_STAGE_HEIGHT as i32
        )));
        assert!(!ops.contains(&WindowOp::Focus));
        assert!(OverlayModel::<FakeText>::wants_frames(&model, Instant::now()));
        // 刚唤醒无文字时为 48×48 紧凑圆球。
        assert_eq!(model.capsule_current_geom(), CapsuleGeom::ORB);

        // 说话变长后自动舒展并折行增高，圆角平滑收敛至 18px。
        model.apply(
            Command::UpdateCapsule {
                phase: CapsulePhase::Listening,
                text: "Rust 相对来说最大的优势是什么，和 C++、Go 相比在写桌面端软件时值不值得用？".into(),
            },
            &cx(&FakeText),
        );
        assert_eq!(model.capsule_target.w, CAPSULE_MAX_WIDTH);
        assert!(model.capsule_target.h > CAPSULE_ORB_SIZE);
        assert_eq!(model.capsule_target.r, CAPSULE_WRAP_RADIUS);
        model.on_frame(0.42, &cx(&FakeText));
        assert!(model.capsule_current_geom().h > CAPSULE_ORB_SIZE);

        // 聆听中点击胶囊触发结束说话；右键取消。
        assert_eq!(
            actions(model.input(UiInput::Click(ID_CAPSULE), &cx(&FakeText))),
            vec![AnswerAction::StopVoice]
        );
        assert_eq!(
            actions(model.input(UiInput::RightClick(ID_CAPSULE), &cx(&FakeText))),
            vec![AnswerAction::CancelVoice]
        );

        // 切换到思考态后自动回缩成紧凑单行状态胶囊（44px 高），点击触发提前展开。
        model.apply(
            Command::UpdateCapsule {
                phase: CapsulePhase::Thinking,
                text: "联网检索与分析".into(),
            },
            &cx(&FakeText),
        );
        assert_eq!(model.capsule_target.h, CAPSULE_THINK_HEIGHT);
        assert!(model.capsule_target.w < CAPSULE_MAX_WIDTH);
        assert_eq!(
            actions(model.input(UiInput::Click(ID_CAPSULE), &cx(&FakeText))),
            vec![AnswerAction::ExpandCapsule]
        );

        // 收到完整回答快照时，原地从胶囊形变为完整卡片，且普通退场走静态合成。
        model.apply(
            Command::Show {
                view: view("回答已生成"),
                pointer: (0, 0),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.capsule.is_none());
        assert!(model.flight.is_some());
        assert!(!OverlayModel::<FakeText>::is_static_transition(&model));
        let t0 = cx(&FakeText);
        model.on_frame(0.016, &t0);
        let later = Cx {
            now: t0.now + Duration::from_millis(450),
            dpi: 96,
            area: PxRect::default(),
            text: &FakeText,
        };
        model.on_frame(0.45, &later);
        assert!(model.flight.is_none());
        model.apply(Command::Hide(MotionKind::Appear), &later);
        assert!(OverlayModel::<FakeText>::is_static_transition(&model));
    }

    #[test]
    fn dock_add_capsule_morphs_from_plus_and_grows_leftward_when_right_docked() {
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        let add_rect = PxRect::new(1856, 466, 34, 34);
        model.apply(
            Command::ShowCapsule {
                phase: CapsulePhase::Listening,
                text: String::new(),
                pointer: (0, 0),
                work: WORK,
                anchor: CapsuleAnchor::DockAdd {
                    add_rect,
                    grow_left: true,
                },
            },
            &cx(&FakeText),
        );
        // 首帧起于 + 按钮精确尺寸与右缘坐标。
        let stage = model.animated_bounds();
        let (vis0, _) = model.capsule_rect();
        assert_eq!(stage.x + vis0.left.round() as i32, add_rect.x);
        assert_eq!(stage.x + vis0.right.round() as i32, add_rect.right());
        assert_eq!(stage.y + vis0.top.round() as i32, add_rect.y);

        // 首帧推进发出 CapsuleTakenOver 通知停靠栏隐藏原 +，并平滑长大至 52×52 悬浮球。
        let ops = model.on_frame(0.016, &cx(&FakeText));
        assert!(ops.contains(&WindowOp::Action(AnswerAction::CapsuleTakenOver)));
        model.on_frame(0.40, &cx(&FakeText));
        assert_eq!(model.capsule_current_geom(), CapsuleGeom::ORB);

        // 说话出字后右缘锚定不变、向左延展，绝不撞屏幕右边界。
        model.apply(
            Command::UpdateCapsule {
                phase: CapsulePhase::Listening,
                text: "帮我查一下今天天气".into(),
            },
            &cx(&FakeText),
        );
        model.on_frame(0.42, &cx(&FakeText));
        let (vis1, _) = model.capsule_rect();
        assert_eq!(stage.x + vis1.right.round() as i32, add_rect.right());
        assert!(vis1.left < vis0.left);
    }

    #[test]
    fn scrolling_up_while_streaming_disengages_auto_follow_and_anchors_answer_on_finish() {
        let mut v = view(&"第一段内容\n\n".repeat(30));
        v.streaming = true;
        v.steps = vec![
            AnswerStep {
                label: "正在检索联网信息".into(),
                state: StepState::Done,
            },
            AnswerStep {
                label: "正在整理答案".into(),
                state: StepState::Active,
            },
        ];
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v.clone(),
                pointer: (0, 0),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.scroll.overflows());
        assert!(model.scroll.at_bottom());

        // 用户在流式输出期间向上滚轮：立即解除自动贴底，后续新流式增量不再拉回底部。
        model.wheel(Point::new(PAD_X + 10.0, HEADER + 20.0), 4.0, &cx(&FakeText));
        assert!(!model.follow_bottom);
        let reading_offset = model.scroll.offset();
        assert!(reading_offset < model.scroll.max_offset() - 50.0);

        v.text.push_str(&"新增流式段落\n\n".repeat(12));
        model.apply(Command::Update(v.clone()), &cx(&FakeText));
        assert!((model.scroll.offset() - reading_offset).abs() < 0.5);

        // 流式结束时步骤列表收起为摘要行，正文顶部上移但当前阅读行在视口内的相对位置保持不变。
        let screen_y_before = model.content.answer_top - model.scroll.offset();
        v.streaming = false;
        v.steps[1].state = StepState::Done;
        model.apply(Command::Update(v), &cx(&FakeText));
        let screen_y_after = model.content.answer_top - model.scroll.offset();
        assert!((screen_y_after - screen_y_before).abs() < 0.5);
    }

    #[test]
    fn inline_permission_bar_emits_allow_and_deny_actions() {
        let mut v = view("正在分析项目文件…");
        v.streaming = true;
        v.pending_permission = Some(PermissionPrompt {
            request_id: "perm-1".into(),
            title: "执行终端命令".into(),
            detail: "git status".into(),
        });
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (0, 0),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.perm_bar.height() > 0.0);
        let (deny_rect, allow_rect) = model.permission_buttons();
        let hit = <Answer<Rc<FakeLayout>> as OverlayModel<FakeText>>::hit(&model);
        let to_px = |r: Rect| {
            let c = center(r);
            (c.x.round() as i32, c.y.round() as i32)
        };
        assert_eq!(hit.at(to_px(allow_rect)).map(|r| r.id), Some(ID_PERM_ALLOW));
        assert_eq!(hit.at(to_px(deny_rect)).map(|r| r.id), Some(ID_PERM_DENY));

        let mut ops = Vec::new();
        model.click(ID_PERM_ALLOW, Instant::now(), &mut ops);
        assert!(ops.contains(&WindowOp::Action(AnswerAction::RespondPermission {
            request_id: "perm-1".into(),
            allow: true,
        })));

        let mut ops = Vec::new();
        model.click(ID_PERM_DENY, Instant::now(), &mut ops);
        assert!(ops.contains(&WindowOp::Action(AnswerAction::RespondPermission {
            request_id: "perm-1".into(),
            allow: false,
        })));
    }

    #[test]
    fn answer_window_uses_opaque_surface_and_expands_earlier_turns_by_default() {
        let light = Palette::for_look(&Look::WINDOWS_LEGACY);
        assert_eq!(light.panel_alpha, 1.0);
        let mut dark_look = Look::WINDOWS_LEGACY;
        dark_look.theme.tone = Tone::Dark;
        let dark = Palette::for_look(&dark_look);
        assert_eq!(dark.panel_alpha, 1.0);

        let mut v = view("最新追问回答");
        v.earlier = vec![Turn {
            question: "这是个啥呢？".into(),
            answer: "这是第一轮完整回答".into(),
        }];
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (0, 0),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.earlier_open);
        assert_eq!(model.content.earlier.len(), 1);
        assert!(<Answer<Rc<FakeLayout>> as OverlayModel<FakeText>>::glass(&model).is_empty());
    }

    #[test]
    fn capsule_drag_release_preserves_exact_position_and_matches_dock_width() {
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::ShowCapsule {
                phase: CapsulePhase::Thinking,
                text: "深度思考中…".into(),
                pointer: (300, 200),
                work: WORK,
                anchor: CapsuleAnchor::CursorLeft,
            },
            &cx(&FakeText),
        );
        assert_eq!(model.capsule_target.w, DOCK_PILL_WIDTH);
        let stage_w = CAPSULE_STAGE_WIDTH as i32;
        let stage_h = CAPSULE_STAGE_HEIGHT as i32;
        let dropped = PxRect::new(640, 410, stage_w, stage_h);
        let drag_ops =
            model.window_event(WindowEvent::SystemDragEnded { bounds: dropped }, &cx(&FakeText));
        // 松手后保持精确落位，不重复扣除 CAPSULE_PAD_X/Y 导致向左上偏移。
        assert_eq!(model.bounds_for_capsule(), dropped);
        // 同时上报视觉胶囊矩形，供首次折叠就近吸附。
        assert!(drag_ops.iter().any(|op| matches!(
            op,
            WindowOp::Action(AnswerAction::Dragged { bounds, .. })
                if bounds.x == 640 + CAPSULE_PAD_X as i32 && bounds.y == 410 + CAPSULE_PAD_Y as i32
        )));

        // 右缘锚定（从右侧 `+` 变身）拖放同样零位移。
        model.capsule_grow_left = true;
        let dropped_right = PxRect::new(900, 320, stage_w, stage_h);
        model.window_event(
            WindowEvent::SystemDragEnded {
                bounds: dropped_right,
            },
            &cx(&FakeText),
        );
        assert_eq!(model.bounds_for_capsule(), dropped_right);
    }

    #[test]
    fn earlier_turn_links_and_local_paths_open_with_hand_cursor() {
        let mut v = view("配置文件在 D:\\Demo\\config.json");
        v.earlier = vec![Turn {
            question: "官方文档在哪？".into(),
            answer: "见[官网](https://example.com/docs)".into(),
        }];
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: v,
                pointer: (0, 0),
                work: WORK,
                focus: true,
                motion: MotionKind::Appear,
                dock_rect: None,
                open_history: false,
            },
            &cx(&FakeText),
        );
        let earlier_top = model.content.earlier[0].2;
        let earlier_link_pt = Point::new(PAD_X + 18.0, model.body.top + earlier_top + 8.0);
        let hit = <Answer<Rc<FakeLayout>> as OverlayModel<FakeText>>::hit(&model);
        assert_eq!(
            hit.at((earlier_link_pt.x as i32, earlier_link_pt.y as i32))
                .map(|r| r.kind),
            Some(HitKind::TextLink)
        );
        model.input(
            UiInput::PointPress {
                id: ID_BODY,
                point: earlier_link_pt,
            },
            &cx(&FakeText),
        );
        let opened_earlier = actions(model.input(
            UiInput::PointRelease {
                id: ID_BODY,
                point: earlier_link_pt,
            },
            &cx(&FakeText),
        ));
        assert_eq!(
            opened_earlier,
            vec![AnswerAction::OpenLink("https://example.com/docs".into())]
        );

        let path_pt = Point::new(
            PAD_X + 72.0,
            model.body.top + model.content.answer_top + 8.0,
        );
        model.input(
            UiInput::PointPress {
                id: ID_BODY,
                point: path_pt,
            },
            &cx(&FakeText),
        );
        let opened_path = actions(model.input(
            UiInput::PointRelease {
                id: ID_BODY,
                point: path_pt,
            },
            &cx(&FakeText),
        ));
        assert_eq!(
            opened_path,
            vec![AnswerAction::OpenLink("D:\\Demo\\config.json".into())]
        );
    }
}
