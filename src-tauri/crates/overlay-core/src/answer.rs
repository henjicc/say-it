//! 智能助手回答窗：轻盈半透明悬浮卡片，贴着选区或指针出现，高度随内容伸缩，
//! 超过上限后正文滚动。遵循无多余分割线、图标优先与悬停提示的设计：
//! 顶部仅保留状态点、短标题、上下文小图标与挂起/置顶/关闭三枚纯图标；
//! 正文区展示步骤进度（完成后自动收起）、可选中的 Markdown 回答、纯图标动作栏与引用芯片；
//! 底部为柔和底色输入胶囊，支持运行中随时插话补充与看屏/联网切换。
use crate::anim::{approach, ease_in_out_cubic, Transition};
use crate::canvas::{
    Canvas, FontFamily, ParagraphAlign, SvgIcon, TextAlign, TextEngine, TextStyle,
    UniformLineSpacing,
};
use crate::geom::{Color, Point, PxRect, Rect, Shape, Stroke, Transform};
use crate::indicator::wave_scale;
use crate::look::{Look, Profile, Tone};
use crate::ui::gesture::ClickCounter;
use crate::ui::rich_text::{RichText, RichTheme};
use crate::ui::scroll::Scroll;
use crate::ui::text_field::{FieldColors, FieldEvent, TextField};
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::*;
use std::time::{Duration, Instant};

const WIDTH: f32 = 520.0;
const CAPSULE_ORB_SIZE: f32 = 48.0;
const CAPSULE_ORB_RADIUS: f32 = 24.0;
const CAPSULE_MAX_WIDTH: f32 = 326.0;
const CAPSULE_MAX_HEIGHT: f32 = 112.0;
const CAPSULE_THINK_HEIGHT: f32 = 44.0;
const CAPSULE_THINK_RADIUS: f32 = 22.0;
const CAPSULE_WRAP_RADIUS: f32 = 18.0;
const CAPSULE_PAD_X: f32 = 16.0;
const CAPSULE_PAD_Y: f32 = 14.0;
const CAPSULE_STAGE_WIDTH: f32 = CAPSULE_MAX_WIDTH + CAPSULE_PAD_X * 2.0;
const CAPSULE_STAGE_HEIGHT: f32 = CAPSULE_MAX_HEIGHT + CAPSULE_PAD_Y * 2.0;
const CAPSULE_CURSOR_OFFSET: f32 = 14.0;
const CAPSULE_MORPH_MS: f32 = 380.0;
const CAPSULE_STATUS_MS: f32 = 260.0;
const MORPH_MS: f32 = 420.0;
const FOLD_MORPH_MS: f32 = 360.0;
const DOCK_PILL_WIDTH: f32 = 212.0;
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
const DOCK_FOLD_SLIDE_DIP: f32 = 36.0;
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
const ID_CAPSULE: u16 = 21;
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

/// 语音助手鼠标跟随胶囊所处阶段：聆听录音波形 / 思考检索处理中。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapsulePhase {
    Listening,
    Thinking,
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
    /// 是否允许挂起折叠为右侧桌面气泡（语音助手会话为 true）。
    pub can_fold: bool,
    /// 通过 `+` 新建的空白提问卡片。
    pub is_blank: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// 显示新回答。pointer 为期望位置，work 为所在屏的工作区（DesktopPx）；
    /// focus 时取得键盘焦点；motion 控制入场方向；open_history 为 true 时直接切到历史记录列表。
    Show {
        view: AnswerView,
        pointer: (i32, i32),
        work: PxRect,
        focus: bool,
        motion: MotionKind,
        open_history: bool,
    },
    /// 同一回答的更新（流式输出、置顶变化、出错、步骤/播报变化）。
    Update(AnswerView),
    /// 弹窗内历史记录列表数据。
    SetHistory(Vec<HistoryItem>),
    /// 在鼠标位置附近弹出语音助手紧凑胶囊（聆听 / 思考），随后由 `Show` 原地形变为完整卡片。
    ShowCapsule {
        phase: CapsulePhase,
        text: String,
        pointer: (i32, i32),
        work: PxRect,
    },
    /// 更新语音助手胶囊的阶段或实时转写/步骤提示文案。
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
    Hide(MotionKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerAction {
    Close,
    Fold,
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
    /// 打开弹窗内历史记录列表（请求后端拉取语音助手历史）。
    OpenHistory,
    /// 点击某条历史记录，恢复为可继续阅读/追问的会话。
    SelectHistory(String),
    /// 在历史视图中点击新建空白对话。
    NewSession,
    /// 点击思考中的语音助手胶囊，提前展开为完整回答卡片。
    ExpandCapsule,
}

/// 正文里的一个可点区域与它所在的内容坐标。
#[derive(Clone, Copy, Default)]
struct ContentRect {
    rect: Rect,
    shown: bool,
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
    reasoning_row: ContentRect,
    reasoning_text: Option<(L, f32)>,
    answer_top: f32,
    status: Option<(L, f32, bool)>,
    tts: ContentRect,
    regenerate: ContentRect,
    copy: ContentRect,
    insert: ContentRect,
    citations: Vec<(ContentRect, String, String)>,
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

pub struct Answer<L> {
    look: Look,
    dpi: u32,
    visible: bool,
    transition: Transition,
    exiting: bool,
    enter_motion: MotionKind,
    exit_motion: MotionKind,
    /// 鼠标跟随语音胶囊模式；非 `None` 时显示流体变形圆球/语泡/状态胶囊，收到 `Show` 时原地形变为完整卡片。
    capsule: Option<(CapsulePhase, String)>,
    capsule_from: CapsuleGeom,
    capsule_target: CapsuleGeom,
    capsule_t: f32,
    capsule_status_t: f32,
    /// 胶囊/停靠气泡 → 完整卡片的形变进度（0.0 = 起始胶囊，1.0 = 完整卡片）。
    morph: f32,
    /// 形变起始矩形与圆角（卡片本地 DIP 坐标），让胶囊或停靠气泡从原位置无缝展开。
    morph_from: Rect,
    morph_from_radius: f32,
    /// 胶囊展开瞬间暂存旧状态，供前段交叉淡出。
    morph_from_label: Option<(CapsulePhase, String)>,
    /// 挂起折叠为停靠气泡的形变进度（0.0 = 完整卡片，1.0 = 212×38 停靠胶囊）。
    fold_morph: f32,
    view: AnswerView,
    rich: RichText<L>,
    earlier_rich: Vec<RichText<L>>,
    field: TextField<L>,
    scroll: Scroll,
    /// 流式输出期间是否跟随底部；用户向上滚动后立即解除，滚回最底才重新开启。
    follow_bottom: bool,
    history_scroll: Scroll,
    history_open: bool,
    history_items: Vec<HistoryItem>,
    history_loading: bool,
    content: Content<L>,
    /// 目标窗口高度与当前动画插值高度（DIP）。
    height: f32,
    display_height: f32,
    body: Rect,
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

/// 随主窗口色调切换的轻盈半透明回答窗配色。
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
                panel_alpha: 0.96,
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
                panel_alpha: 0.94,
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
            morph: 1.0,
            morph_from: Rect::ZERO,
            morph_from_radius: CAPSULE_THINK_RADIUS,
            morph_from_label: None,
            fold_morph: 1.0,
            view: AnswerView::default(),
            rich: RichText::default(),
            earlier_rich: Vec::new(),
            field: TextField::new(MAX_PROMPT_CHARS),
            scroll: Scroll::default(),
            follow_bottom: true,
            history_scroll: Scroll::default(),
            history_open: false,
            history_items: Vec::new(),
            history_loading: false,
            content: Content::default(),
            height: MIN_HEIGHT,
            display_height: MIN_HEIGHT,
            body: Rect::ZERO,
            composer: Rect::ZERO,
            field_text: Rect::ZERO,
            x: 0,
            y: 0,
            work: PxRect::default(),
            earlier_open: false,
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
        (
            Rect::new(
                CAPSULE_PAD_X,
                CAPSULE_PAD_Y,
                CAPSULE_PAD_X + geom.w,
                CAPSULE_PAD_Y + geom.h,
            ),
            geom.r,
        )
    }
    fn measure_capsule_target<E: TextEngine>(
        engine: &E,
        phase: CapsulePhase,
        text: &str,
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
                let display = if trimmed.is_empty() {
                    "正在思考…"
                } else {
                    trimmed
                };
                let st = paint::label_style(13.0, 500);
                let text_w = engine
                    .layout(display, &st, 400.0, CAPSULE_THINK_HEIGHT)
                    .map(|l| engine.metrics(&l).width)
                    .unwrap_or(68.0);
                CapsuleGeom {
                    w: (text_w + 68.0).clamp(152.0, 248.0),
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
    fn bounds_for_capsule(&self) -> PxRect {
        let scale = self.scale();
        let width = (CAPSULE_STAGE_WIDTH * scale).round() as i32;
        let height = (CAPSULE_STAGE_HEIGHT * scale).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let pad_x = (CAPSULE_PAD_X * scale).round() as i32;
        let pad_y = (CAPSULE_PAD_Y * scale).round() as i32;
        let work = self.work;
        let clamp = |value: i32, low: i32, high: i32| value.min(high).max(low);
        let raw_x = self.x - pad_x;
        let raw_y = self.y - pad_y;
        let (x, y) = if work.width > 0 && work.height > 0 {
            (
                clamp(raw_x, work.x + edge - pad_x, work.right() - width - edge + pad_x),
                clamp(raw_y, work.y + edge - pad_y, work.bottom() - height - edge + pad_y),
            )
        } else {
            (raw_x, raw_y)
        };
        PxRect::new(x, y, width, height)
    }
    fn is_folding_to_dock(&self) -> bool {
        self.exiting && self.capsule.is_none() && self.exit_motion != MotionKind::Appear
    }
    fn dock_pill_rect(&self, motion: MotionKind) -> Rect {
        match motion {
            MotionKind::LeftDock => Rect::new(0.0, 0.0, DOCK_PILL_WIDTH, DOCK_PILL_HEIGHT),
            MotionKind::RightDock | MotionKind::Appear => {
                Rect::new(WIDTH - DOCK_PILL_WIDTH, 0.0, WIDTH, DOCK_PILL_HEIGHT)
            }
        }
    }
    fn animated_bounds(&self) -> PxRect {
        let mut rect = if self.capsule.is_some() {
            self.bounds_for_capsule()
        } else {
            self.bounds_for_height(self.display_height)
        };
        let scale = self.scale();
        if self.is_folding_to_dock() {
            let t = ease_in_out_cubic(self.fold_morph.clamp(0.0, 1.0));
            match self.exit_motion {
                MotionKind::RightDock => {
                    rect.x += (t * DOCK_FOLD_SLIDE_DIP * scale).round() as i32;
                }
                MotionKind::LeftDock => {
                    rect.x -= (t * DOCK_FOLD_SLIDE_DIP * scale).round() as i32;
                }
                MotionKind::Appear => {}
            }
            return rect;
        }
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
    fn placeholder(&self) -> String {
        if self.view.is_blank {
            return match &self.view.hotkey {
                Some(key) if self.focused => format!("输入问题，或按住 {key} 说…"),
                _ => "输入问题或按快捷键说话…".into(),
            };
        }
        if self.view.streaming {
            return "随时插话补充，立即融入当前回答…".into();
        }
        match (&self.view.hotkey, self.focused) {
            (Some(key), true) => format!("继续追问，或按住 {key} 说…"),
            _ => "继续追问…".into(),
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

    /// 根据给定窗口高度更新正文与底部输入区位置，保证高度平滑过渡时底部胶囊始终贴底。
    fn sync_rects_for_height(&mut self, dip_height: f32) {
        let composer_h = if self.history_open {
            0.0
        } else {
            self.composer_height()
        };
        let left_toggles_w = if self.show_composer_toggles() {
            SMALL_BTN * 2.0 + 12.0
        } else {
            0.0
        };
        let right_actions_w = SMALL_BTN * 2.0 + 10.0;
        self.body = Rect::new(0.0, HEADER, WIDTH, (dip_height - composer_h).max(HEADER + 24.0));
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

    /// 按当前快照重排正文与输入区，更新目标窗口高度；返回目标矩形是否变了。
    fn relayout<T: TextEngine<Layout = L>>(&mut self, engine: &T) -> bool {
        let before = self.bounds();
        if self.history_open {
            let content_h = self.history_content_height();
            self.height = (HEADER + content_h).clamp(HISTORY_MIN_HEIGHT, HISTORY_MAX_HEIGHT);
            self.display_height = self.height;
            self.sync_rects_for_height(self.display_height);
            self.history_scroll
                .set_extent(content_h, self.body.height(), false);
            return before != self.bounds();
        }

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
        self.rich.set_markdown(&self.view.text);
        self.rich.layout(engine, inner, &self.rich_theme(1.0));
        y += self.rich.height();
        let status = match (&self.view.error, self.view.text.is_empty()) {
            (Some(error), _) => Some((error.clone(), true)),
            (None, true) if self.view.is_blank => Some(("问我任何问题，支持看屏理解与联网检索".into(), false)),
            (None, true) if self.view.streaming && self.view.steps.is_empty() => {
                Some(("正在思考并生成回答…".into(), false))
            }
            (None, true) if !self.view.streaming => Some(("正在等待回答…".into(), false)),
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
            let mut placed: Vec<(ContentRect, String, String)> = Vec::new();
            for cite in self.view.citations.iter().take(MAX_CITATIONS).rev() {
                let host = if cite.host.is_empty() {
                    cite.title.as_str()
                } else {
                    cite.host.as_str()
                };
                let chip_text: String = host.chars().take(20).collect();
                let chip_w = engine
                    .layout(&chip_text, &paint::label_style(11.0, 400), 140.0, 22.0)
                    .map(|l| engine.metrics(&l).width + 14.0)
                    .unwrap_or(68.0)
                    .clamp(48.0, 148.0);
                if cx_right - chip_w < x {
                    break;
                }
                let chip_rect = Rect::new(cx_right - chip_w, y + 3.0, cx_right, y + BUTTON - 3.0);
                cx_right -= chip_w + 5.0;
                placed.push((
                    ContentRect {
                        rect: chip_rect,
                        shown: true,
                    },
                    chip_text,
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
        let wanted = HEADER + self.content.height + composer_h;
        self.height = wanted.clamp(MIN_HEIGHT, MAX_HEIGHT);
        // 先同步最新窗口高度与正文视口，再更新滚动范围，避免流式增高期间用旧视口高度算错滚动位置导致跳动。
        self.display_height = self.height;
        self.sync_rects_for_height(self.display_height);
        let stick = self.view.streaming && self.follow_bottom;
        let top_delta = self.content.answer_top - prev_answer_top;
        let anchor_shift = !stick && self.scroll.offset() > 0.5 && top_delta.abs() > 0.5;
        if anchor_shift && top_delta < 0.0 {
            self.scroll.scroll_by(top_delta);
        }
        self.scroll
            .set_extent(self.content.height, self.body.height(), stick);
        if anchor_shift && top_delta > 0.0 {
            self.scroll.scroll_by(top_delta);
        }
        before != self.bounds()
    }

    fn on_screen(&self, rect: ContentRect) -> Option<Rect> {
        if !rect.shown {
            return None;
        }
        let r = moved(rect.rect, PAD_X, self.body.top - self.scroll.offset());
        intersect(r, self.body)
    }
    fn answer_point(&self, point: Point) -> Point {
        Point::new(
            point.x - PAD_X,
            point.y - self.body.top + self.scroll.offset() - self.content.answer_top,
        )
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
    fn refresh<T: TextEngine<Layout = L>>(&mut self, engine: &T, ops: &mut Ops<AnswerAction>) {
        if self.relayout(engine) {
            self.display_height = self.height;
            self.sync_rects_for_height(self.height);
            ops.push(WindowOp::SetBounds(self.animated_bounds()));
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
            if let Some((_, _, url)) = self.content.citations.get(idx) {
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
            ID_EARLIER => self.earlier_open = !self.earlier_open,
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
    ) {
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let backdrop = match (self.pressed == Some(id), self.hover == Some(id)) {
            (true, _) => Some(if light { 0.1 } else { 0.14 }),
            (false, true) => Some(if light { 0.055 } else { 0.08 }),
            _ => None,
        };
        if let Some(alpha) = backdrop {
            canvas.fill_rounded_rect(rect, 6.0, self.color(palette.backdrop, alpha));
        }
        let color = if active {
            self.color(palette.accent_text, 1.0)
        } else if self.hover == Some(id) {
            self.color(palette.fg, 1.0)
        } else {
            self.color(palette.subtle, 0.92)
        };
        self.draw_icon(canvas, icon, rect, color);
    }

    fn draw_fluid_dots<C: Canvas>(&self, canvas: &mut C, pos: Point, r: f32, gap: f32, color: Color, now: Instant) {
        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
        paint::fluid_dots(canvas, pos, r, gap, color, elapsed);
    }

    fn draw_body<C: Canvas>(&self, canvas: &mut C, now: Instant)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let dim = if self.voice.is_some() { 0.45 } else { 1.0 };
        let theme = self.rich_theme(dim);
        let origin = Point::new(PAD_X, self.body.top - self.scroll.offset());
        let at = |r: Rect| moved(r, origin.x, origin.y);
        let visible = (
            self.scroll.offset(),
            self.scroll.offset() + self.body.height(),
        );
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
            let label = format!("前 {} 轮 · {summary}", self.view.earlier.len());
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
                &self.rich_theme(0.72 * dim),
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
            let label = format!("已完成 {} 步处理", self.view.steps.len());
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
                paint::label(
                    canvas,
                    &step.label,
                    &paint::label_style(CAPTION_SIZE, 400),
                    Rect::new(row_rect.left + 20.0, row_rect.top, row_rect.right, row_rect.bottom),
                    self.color(text_color, dim),
                );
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
                "思考中…"
            } else {
                "思考过程"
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
        self.rich.draw(
            canvas,
            Point::new(origin.x, origin.y + answer_top),
            (visible.0 - answer_top, visible.1 - answer_top),
            &theme,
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
            );
        }
        if content.copy.shown {
            let icon = if self.copied { &CHECK_ICON } else { &COPY_ICON };
            self.icon_button(canvas, ID_COPY, icon, at(content.copy.rect), self.copied);
        }
        if content.insert.shown {
            self.icon_button(
                canvas,
                ID_INSERT,
                &INSERT_ICON,
                at(content.insert.rect),
                self.hover == Some(ID_INSERT),
            );
        }
        if content.regenerate.shown {
            self.icon_button(
                canvas,
                ID_REGENERATE,
                &REGENERATE_ICON,
                at(content.regenerate.rect),
                false,
            );
        }
        for (idx, (chip, host, _)) in content.citations.iter().enumerate() {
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
            paint::label(
                canvas,
                host,
                &paint::label_style(11.0, 400),
                Rect::new(r.left + 7.0, r.top, r.right - 7.0, r.bottom),
                self.color(if hovered { palette.accent_text } else { palette.subtle }, dim),
            );
        }

        canvas.restore();
        self.scroll
            .draw(canvas, self.body, self.color(palette.border, palette.border_alpha));
    }

    fn draw_history<C: Canvas>(&self, canvas: &mut C) {
        let palette = self.palette();
        let origin = Point::new(PAD_X, self.body.top - self.history_scroll.offset());
        canvas.save();
        canvas.clip_rect(self.body);

        if self.history_loading && self.history_items.is_empty() {
            let mut st = paint::label_style(SMALL_SIZE, 400);
            st.align = TextAlign::Center;
            paint::label(
                canvas,
                "正在载入历史记录…",
                &st,
                Rect::new(PAD_X, self.body.top + 36.0, WIDTH - PAD_X, self.body.top + 64.0),
                self.color(palette.subtle, 0.9),
            );
        } else if self.history_items.is_empty() {
            let mut st = paint::label_style(SMALL_SIZE, 400);
            st.align = TextAlign::Center;
            paint::label(
                canvas,
                "暂无语音助手历史记录",
                &st,
                Rect::new(PAD_X, self.body.top + 36.0, WIDTH - PAD_X, self.body.top + 64.0),
                self.color(palette.subtle, 0.85),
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
                            },
                        ),
                    );
                }
                let time_w = canvas
                    .text()
                    .layout(&item.time_label, &time_style, 100.0, 22.0)
                    .map(|l| canvas.text().metrics(&l).width)
                    .unwrap_or(44.0)
                    .min(96.0);
                let time_left = rect.right - 10.0 - time_w;
                paint::label(
                    canvas,
                    &item.title,
                    &title_style,
                    Rect::new(rect.left + 10.0, rect.top + 6.0, (time_left - 8.0).max(rect.left + 40.0), rect.top + 28.0),
                    self.color(palette.fg, 0.94),
                );
                paint::label(
                    canvas,
                    &item.time_label,
                    &time_style,
                    Rect::new(time_left, rect.top + 6.0, rect.right - 10.0, rect.top + 28.0),
                    self.color(palette.faint, 0.95),
                );
                paint::label(
                    canvas,
                    &item.preview,
                    &preview_style,
                    Rect::new(rect.left + 10.0, rect.top + 29.0, rect.right - 10.0, rect.bottom - 7.0),
                    self.color(if hovered { palette.muted } else { palette.subtle }, 0.92),
                );
            }
        }

        canvas.restore();
        self.history_scroll
            .draw(canvas, self.body, self.color(palette.border, palette.border_alpha));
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

    fn draw_composer<C: Canvas>(&self, canvas: &mut C)
    where
        C::Text: TextEngine<Layout = L>,
    {
        let palette = self.palette();
        let r = self.composer;
        if let Some((text, hotkey)) = &self.voice {
            let hovered = self.hover == Some(ID_STRIP);
            canvas.fill_rounded_rect(r, 11.0, self.color(palette.accent, 0.12));
            canvas.stroke_rounded_rect(
                Rect::new(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
                11.0,
                self.color(palette.accent, if hovered { 0.7 } else { 0.45 }),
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
                    self.color(palette.accent_text, 1.0),
                );
                x += bar + gap;
            }
            let shown = if text.is_empty() { "请说…" } else { text.as_str() };
            let mut line = style(15.0, 24.0, 400);
            line.align = TextAlign::Center;
            line.wrap = false;
            if let Some(layout) = canvas.text().layout(shown, &line, r.width() - 24.0, 24.0) {
                canvas.draw_text(
                    &layout,
                    Point::new(r.left + 12.0, r.top + 44.0),
                    self.color(if text.is_empty() { palette.subtle } else { palette.fg }, 1.0),
                    None,
                );
            }
            let hint = match (&self.view.hotkey, hotkey) {
                (Some(key), true) => format!("松开 {key} 发送 · Esc 取消"),
                _ => "说完点这里发送 · Esc 取消".into(),
            };
            let mut caption = paint::label_style(CAPTION_SIZE, 400);
            caption.align = TextAlign::Center;
            paint::label(
                canvas,
                &hint,
                &caption,
                Rect::new(r.left, r.bottom - 26.0, r.right, r.bottom - 8.0),
                self.color(palette.subtle, 1.0),
            );
            return;
        }
        if !self.view.can_follow_up {
            return;
        }

        // 柔和底色输入胶囊，未聚焦时不画硬框线。
        canvas.fill_rounded_rect(r, 10.0, self.color(palette.well, palette.well_alpha));
        if self.focused && self.area == Area::Field {
            canvas.stroke_rounded_rect(
                Rect::new(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
                9.5,
                self.color(palette.accent, 0.42),
                Stroke::plain(1.0),
            );
        }

        if self.show_composer_toggles() {
            let screen_rect = self.toggle_screen_rect();
            let web_rect = self.toggle_web_rect();
            let screen_active = self.view.has_screen && self.view.vision_supported;
            let web_active = self.view.has_web && self.view.web_supported;
            self.icon_button(canvas, ID_TOGGLE_SCREEN, &SCREEN_ICON, screen_rect, screen_active);
            self.icon_button(canvas, ID_TOGGLE_WEB, &GLOBE_ICON, web_rect, web_active);
        }

        self.field.draw(
            canvas,
            self.field_text,
            &self.placeholder(),
            &style(SMALL_SIZE, SMALL_LINE, 400),
            &FieldColors {
                text: self.color(palette.fg, 1.0),
                placeholder: self.color(palette.faint, 1.0),
                caret: self.color(palette.fg, 1.0),
                selection: self.color(palette.accent, 0.3),
            },
            self.focused && self.area == Area::Field,
        );

        let mic = self.mic_button();
        self.icon_button(canvas, ID_MIC, &MIC_ICON, mic, false);

        let send = self.send_button();
        if self.can_send() {
            canvas.fill_rounded_rect(send, 8.0, self.color(palette.accent, 1.0));
            self.draw_icon_sized(canvas, &SEND_ICON, send, 14.0, self.color(palette.white, 1.0));
        } else {
            canvas.fill_rounded_rect(
                send,
                8.0,
                self.color(palette.surface, palette.surface_alpha * 1.1),
            );
            self.draw_icon_sized(canvas, &SEND_ICON, send, 14.0, self.color(palette.faint, 0.9));
        }
    }

    fn tooltip_for_hover(&self) -> Option<(Rect, &'static str)> {
        let id = self.hover?;
        if self.history_open {
            let (back, new_btn, pin, close) = history_header_buttons();
            return match id {
                ID_HISTORY_BACK => Some((back, "返回当前对话")),
                ID_HISTORY_NEW => Some((new_btn, "新建对话")),
                ID_PIN => Some((pin, if self.view.pinned { "取消置顶" } else { "置顶窗口" })),
                ID_CLOSE => Some((close, "关闭")),
                _ => None,
            };
        }
        let (history, fold, pin, close) = header_buttons(self.view.can_fold);
        match id {
            ID_HISTORY if self.view.can_fold => Some((history?, "历史记录")),
            ID_FOLD if self.view.can_fold => Some((fold?, "挂起为桌面气泡")),
            ID_PIN => Some((pin, if self.view.pinned { "取消置顶" } else { "置顶窗口" })),
            ID_CLOSE => Some((close, "关闭")),
            ID_TTS => self
                .on_screen(self.content.tts)
                .map(|r| (r, if self.view.tts_playing { "停止朗读" } else { "朗读回答" })),
            ID_COPY => self
                .on_screen(self.content.copy)
                .map(|r| (r, if self.copied { "已复制" } else { "复制全文" })),
            ID_INSERT => self
                .on_screen(self.content.insert)
                .map(|r| (r, "插入到光标处")),
            ID_REGENERATE => self
                .on_screen(self.content.regenerate)
                .map(|r| (r, "重新生成")),
            ID_TOGGLE_SCREEN if self.show_composer_toggles() => Some((
                self.toggle_screen_rect(),
                if !self.view.vision_supported {
                    "当前模型无视觉，自动回退文字上下文"
                } else if self.view.has_screen {
                    "看屏截图：已开启"
                } else {
                    "看屏截图：已关闭"
                },
            )),
            ID_TOGGLE_WEB if self.show_composer_toggles() => Some((
                self.toggle_web_rect(),
                if !self.view.web_supported {
                    "当前模型不支持联网"
                } else if self.view.has_web {
                    "联网搜索：已开启"
                } else {
                    "联网搜索：已关闭"
                },
            )),
            ID_MIC if self.view.can_follow_up && self.voice.is_none() => Some((
                self.mic_button(),
                if self.view.streaming { "语音插话补充" } else { "语音追问" },
            )),
            ID_SEND if self.view.can_follow_up && self.voice.is_none() => Some((
                self.send_button(),
                if self.view.streaming { "插话补充" } else { "发送" },
            )),
            _ => None,
        }
    }

    fn draw_tooltip<C: Canvas>(&self, canvas: &mut C) {
        let Some((anchor, text)) = self.tooltip_for_hover() else {
            return;
        };
        let style = paint::label_style(11.0, 400);
        let tw = canvas
            .text()
            .layout(text, &style, 260.0, 22.0)
            .map(|l| canvas.text().metrics(&l).width + 14.0)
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
        paint::label(
            canvas,
            text,
            &style,
            Rect::new(box_rect.left + 7.0, box_rect.top, box_rect.right - 7.0, box_rect.bottom),
            Color::new(0.96, 0.97, 0.99, 0.96),
        );
    }

    fn draw_capsule<C: Canvas>(&self, canvas: &mut C, phase: CapsulePhase, text: &str, now: Instant) {
        let palette = self.palette();
        let light = self.look.theme.tone == Tone::Light;
        let (rect, radius) = self.capsule_rect();
        let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
        let hovered = self.hover == Some(ID_CAPSULE);

        // 多层柔和悬浮阴影，与停靠气泡保持同一桌面质感。
        paint::soft_rounded_shadow(
            canvas,
            rect,
            radius,
            light,
            1.0,
            if hovered { 0.4 } else { 0.0 },
        );
        canvas.fill_rounded_rect(rect, radius, self.color(palette.panel, palette.panel_alpha));
        let border_alpha = if hovered {
            palette.border_alpha + 0.08
        } else {
            palette.border_alpha
        };
        canvas.stroke_rounded_rect(
            Rect::new(rect.left + 0.5, rect.top + 0.5, rect.right - 0.5, rect.bottom - 0.5),
            (radius - 0.5).max(0.0),
            self.color(palette.border, border_alpha),
            Stroke::plain(1.0),
        );

        canvas.save();
        canvas.clip_rect(rect);
        self.draw_capsule_contents(canvas, rect, phase, text, 1.0, now, elapsed);
        canvas.restore();
    }

    fn draw_capsule_contents<C: Canvas>(
        &self,
        canvas: &mut C,
        rect: Rect,
        phase: CapsulePhase,
        text: &str,
        opacity: f32,
        now: Instant,
        elapsed: f32,
    ) {
        if opacity <= 0.01 {
            return;
        }
        let palette = self.palette();
        let trimmed = text.trim();
        let w = rect.width();
        let h = rect.height();
        match phase {
            CapsulePhase::Listening => {
                // 刚唤醒无文字且处于紧凑圆球态：居中柔和呼吸光环 + 3 根居中小声纹柱。
                if trimmed.is_empty() && w < 72.0 {
                    let cx = (rect.left + rect.right) * 0.5;
                    let cy = (rect.top + rect.bottom) * 0.5;
                    let pulse = 0.5 + 0.5 * (elapsed * 3.4).sin();
                    canvas.fill_circle(
                        Point::new(cx, cy),
                        14.0 + pulse * 4.5,
                        self.color(palette.accent_text, (0.09 + 0.09 * (1.0 - pulse)) * opacity),
                    );
                    let bar_w = 2.4;
                    let bar_gap = 2.6;
                    let total_w = 3.0 * bar_w + 2.0 * bar_gap;
                    let start_x = cx - total_w * 0.5;
                    for i in 0..3 {
                        let level = self.levels[WAVE_BARS - 3 + i];
                        let idle = 0.22 + 0.14 * (elapsed * 4.8 + i as f32 * 0.95).sin().abs();
                        let bh = (5.0 + level.max(idle) * 12.0).clamp(5.0, 17.0);
                        let x = start_x + i as f32 * (bar_w + bar_gap);
                        canvas.fill_rounded_rect(
                            Rect::new(x, cy - bh * 0.5, x + bar_w, cy + bh * 0.5),
                            bar_w * 0.5,
                            self.color(palette.accent_text, 0.92 * opacity),
                        );
                    }
                    return;
                }

                // 开口说话中：左侧 5 根声纹柱对齐首行，右侧单行或自动折行展示完整提问内容。
                let bar_cy = rect.top + 24.0;
                let bar_w = 2.4;
                let bar_gap = 2.4;
                let start_x = rect.left + 16.0;
                for i in 0..5 {
                    let level = self.levels[WAVE_BARS - 5 + i];
                    let idle = 0.18 + 0.12 * (elapsed * 5.0 + i as f32 * 0.9).sin().abs();
                    let bh = (4.5 + level.max(idle) * 13.5).clamp(4.5, 18.0);
                    let x = start_x + i as f32 * (bar_w + bar_gap);
                    canvas.fill_rounded_rect(
                        Rect::new(x, bar_cy - bh * 0.5, x + bar_w, bar_cy + bh * 0.5),
                        bar_w * 0.5,
                        self.color(palette.accent_text, 0.92 * opacity),
                    );
                }

                let text_box = Rect::new(
                    rect.left + 46.0,
                    rect.top + 12.0,
                    rect.right - 16.0,
                    rect.bottom - 12.0,
                );
                if text_box.width() <= 8.0 {
                    return;
                }
                if trimmed.is_empty() {
                    paint::label(
                        canvas,
                        "正在聆听…",
                        &paint::label_style(13.0, 500),
                        Rect::new(text_box.left, rect.top, text_box.right, rect.bottom),
                        self.color(palette.muted, 0.88 * opacity),
                    );
                } else if h <= CAPSULE_ORB_SIZE + 4.0 {
                    paint::label(
                        canvas,
                        trimmed,
                        &paint::label_style(13.5, 500),
                        Rect::new(text_box.left, rect.top, text_box.right, rect.bottom),
                        self.color(palette.fg, 0.95 * opacity),
                    );
                } else {
                    let wrap_style = style(13.5, 21.0, 500);
                    if let Some(layout) =
                        canvas
                            .text()
                            .layout(trimmed, &wrap_style, text_box.width(), f32::MAX)
                    {
                        let m = canvas.text().metrics(&layout);
                        let scroll_y = (m.height - text_box.height()).max(0.0);
                        canvas.save();
                        canvas.clip_rect(text_box);
                        canvas.draw_text(
                            &layout,
                            Point::new(text_box.left, text_box.top - scroll_y),
                            self.color(palette.fg, 0.95 * opacity),
                            None,
                        );
                        canvas.restore();
                    }
                }
            }
            CapsulePhase::Thinking => {
                // 方案 2：流体三点波浪律动 + 缓入缓出状态文案切换（无旋转圈、无底边横条）。
                let cy = (rect.top + rect.bottom) * 0.5;
                self.draw_fluid_dots(
                    canvas,
                    Point::new(rect.left + 26.0, cy),
                    2.65,
                    3.8,
                    self.color(palette.accent_text, 0.95 * opacity),
                    now,
                );
                let display = if trimmed.is_empty() {
                    "正在思考…"
                } else {
                    trimmed
                };
                let status_ease = ease_in_out_cubic(self.capsule_status_t.clamp(0.0, 1.0));
                let dy = (1.0 - status_ease) * 4.0;
                paint::label(
                    canvas,
                    display,
                    &paint::label_style(13.0, 500),
                    Rect::new(rect.left + 48.0, rect.top + dy, rect.right - 16.0, rect.bottom + dy),
                    self.color(palette.fg, 0.94 * status_ease * opacity),
                );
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
        match command {
            Command::Show {
                view,
                pointer,
                work,
                focus,
                motion,
                open_history,
            } => {
                let from_capsule = self.visible && !self.exiting && self.capsule.is_some();
                let capsule_snapshot = if from_capsule {
                    Some((
                        self.bounds_for_capsule(),
                        self.capsule_current_geom(),
                        self.capsule.take(),
                    ))
                } else {
                    self.capsule = None;
                    None
                };
                let first = !self.visible || self.exiting;
                let switched = self.view.session_id != view.session_id;
                self.view = view;
                self.copied = false;
                self.copied_at = None;
                self.exiting = false;
                self.fold_morph = 1.0;
                self.enter_motion = motion;
                self.history_open = open_history;
                if open_history {
                    self.history_loading = true;
                    self.history_scroll = Scroll::default();
                }
                if first || switched || from_capsule {
                    self.earlier_open = false;
                    self.steps_open = false;
                    self.reasoning_open = false;
                    self.voice = None;
                    self.rich.clear_selection();
                    self.scroll = Scroll::default();
                    self.follow_bottom = true;
                    self.area = Area::Field;
                }
                let mut sink = Vec::new();
                self.refresh(cx.text, &mut sink);
                self.display_height = self.height;
                self.sync_rects_for_height(self.height);
                if let Some((old_bounds, old_geom, old_capsule)) = capsule_snapshot {
                    if work.width > 0 && work.height > 0 {
                        self.work = work;
                    }
                    let scale = self.scale();
                    let old_vis_x = old_bounds.x + (CAPSULE_PAD_X * scale).round() as i32;
                    let old_vis_y = old_bounds.y + (CAPSULE_PAD_Y * scale).round() as i32;
                    self.x = old_vis_x;
                    self.y = old_vis_y;
                    let new_bounds = self.bounds();
                    let ox = ((old_vis_x - new_bounds.x) as f32 / scale)
                        .clamp(0.0, (WIDTH - old_geom.w).max(0.0));
                    let oy = ((old_vis_y - new_bounds.y) as f32 / scale)
                        .clamp(0.0, (self.height - old_geom.h).max(0.0));
                    self.morph_from = Rect::new(ox, oy, ox + old_geom.w, oy + old_geom.h);
                    self.morph_from_radius = old_geom.r;
                    self.morph_from_label = old_capsule;
                    self.morph = 0.0;
                } else {
                    self.morph_from_label = None;
                    if first || motion != MotionKind::Appear {
                        self.place(pointer, work);
                    }
                    if motion != MotionKind::Appear {
                        // 从停靠气泡展开：从靠近停靠侧的 212×38 胶囊缓入缓出舒展成完整卡片。
                        self.morph_from = self.dock_pill_rect(motion);
                        self.morph_from_radius = DOCK_PILL_RADIUS;
                        self.morph = 0.0;
                    } else {
                        self.morph = 1.0;
                    }
                }
                self.visible = true;
                self.transition.show();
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
            } => {
                let offset = (CAPSULE_CURSOR_OFFSET * self.scale()).round() as i32;
                let target = Self::measure_capsule_target(cx.text, phase, &text);
                self.capsule = Some((phase, text));
                self.set_capsule_target(target, true);
                self.capsule_status_t = 1.0;
                self.morph = 1.0;
                self.morph_from_label = None;
                self.fold_morph = 1.0;
                self.exiting = false;
                self.enter_motion = MotionKind::Appear;
                self.history_open = false;
                self.voice = None;
                self.hover = None;
                self.pressed = None;
                self.levels = [0.0; WAVE_BARS];
                self.place((pointer.0 + offset, pointer.1 + offset), work);
                self.visible = true;
                self.transition.show();
                return vec![
                    WindowOp::SetBounds(self.animated_bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ];
            }
            Command::UpdateCapsule { phase, text } => {
                if let Some((prev_phase, prev_text)) = &mut self.capsule {
                    let changed_status = *prev_phase != phase || *prev_text != text;
                    *prev_phase = phase;
                    *prev_text = text.clone();
                    let next = Self::measure_capsule_target(cx.text, phase, &text);
                    self.set_capsule_target(next, false);
                    if phase == CapsulePhase::Thinking && changed_status {
                        self.capsule_status_t = 0.0;
                    }
                    return vec![WindowOp::Redraw];
                }
                return Vec::new();
            }
            Command::Update(view) => {
                if view.text != self.view.text {
                    self.copied = false;
                    self.copied_at = None;
                }
                if view.session_id != self.view.session_id {
                    self.earlier_open = false;
                    self.steps_open = false;
                    self.reasoning_open = false;
                    self.voice = None;
                    self.field.set_text("");
                    self.rich.clear_selection();
                    self.scroll = Scroll::default();
                    self.follow_bottom = true;
                }
                self.view = view;
            }
            Command::SetHistory(items) => {
                self.history_items = items;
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
            Command::Hide(motion) => {
                self.voice = None;
                self.hover = None;
                self.pressed = None;
                self.exiting = true;
                self.exit_motion = motion;
                if self.visible && self.capsule.is_none() && motion != MotionKind::Appear {
                    // 挂起折叠：用 360ms 缓入缓出把完整卡片平滑缩成停靠胶囊并向侧边滑去。
                    self.fold_morph = 0.0;
                    return vec![WindowOp::SetInteractive(false), WindowOp::Redraw];
                }
                self.fold_morph = 1.0;
                return if self.transition.hide() {
                    vec![WindowOp::SetInteractive(false), WindowOp::Redraw]
                } else {
                    self.visible = false;
                    self.exiting = false;
                    self.capsule = None;
                    self.morph = 1.0;
                    self.morph_from_label = None;
                    vec![WindowOp::Hide]
                };
            }
        }
        if self.visible {
            self.refresh(cx.text, &mut ops);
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
                        self.rich.press(cx.text, self.answer_point(point), clicks);
                    }
                    ID_FIELD => {
                        self.area = Area::Field;
                        self.rich.clear_selection();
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
                    self.rich.drag(cx.text, self.answer_point(point));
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
                    if let Some(url) = self.rich.release(cx.text, self.answer_point(point)) {
                        ops.push(WindowOp::Action(AnswerAction::OpenLink(url)));
                    }
                }
            }
        }
        self.refresh(cx.text, &mut ops);
        ops
    }

    fn key(&mut self, input: KeyInput, cx: &Cx<'_, T>) -> Ops<AnswerAction> {
        let mut ops = Vec::new();
        if let KeyInput::Down { key, modifiers } = &input {
            let body_selected = !self.history_open && self.area == Area::Body && self.rich.has_selection();
            match key {
                Key::Escape if self.voice.is_some() => {
                    ops.push(WindowOp::Action(AnswerAction::CancelVoice));
                    return ops;
                }
                Key::Escape if self.history_open && (!self.view.is_blank || !self.view.text.is_empty()) => {
                    self.history_open = false;
                    self.hover = None;
                    self.refresh(cx.text, &mut ops);
                    return ops;
                }
                Key::Escape => {
                    ops.push(WindowOp::Action(AnswerAction::Close));
                    return ops;
                }
                Key::Letter('C') if modifiers.command && body_selected => {
                    if let Some(text) = self.rich.selected_text() {
                        ops.push(WindowOp::Action(AnswerAction::Copy(text)));
                    }
                    return ops;
                }
                Key::Letter('A') if modifiers.command && !self.history_open && self.area == Area::Body => {
                    self.rich.select_all();
                    self.refresh(cx.text, &mut ops);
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
            self.rich.clear_selection();
        }
        match self.field.key(cx.text, input) {
            FieldEvent::None | FieldEvent::Unhandled(_) => return ops,
            FieldEvent::Changed => {}
            FieldEvent::Submit => self.send(&mut ops),
            FieldEvent::Copy(text) => ops.push(WindowOp::Action(AnswerAction::Copy(text))),
            FieldEvent::Paste => ops.push(WindowOp::Action(AnswerAction::Paste)),
        }
        self.refresh(cx.text, &mut ops);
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
                self.x = bounds.x;
                self.y = bounds.y;
                Vec::new()
            }
            WindowEvent::DpiChanged { dpi, suggested } => {
                if dpi == 0 || dpi == self.dpi {
                    return Vec::new();
                }
                self.dpi = dpi;
                self.x = suggested.x;
                self.y = suggested.y;
                self.relayout(cx.text);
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
        if self.morph < 1.0 {
            self.morph = (self.morph + dt * 1000.0 / MORPH_MS).min(1.0);
            if self.morph >= 1.0 {
                self.morph_from_label = None;
            }
        }
        if self.is_folding_to_dock() {
            self.fold_morph = (self.fold_morph + dt * 1000.0 / FOLD_MORPH_MS).min(1.0);
            if self.fold_morph >= 1.0 {
                self.visible = false;
                self.exiting = false;
                self.capsule = None;
                self.morph = 1.0;
                self.morph_from_label = None;
                self.transition = Transition::new(false);
                return vec![WindowOp::Hide];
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
        let mut ops = Vec::new();
        if finished && self.transition.is_fully_hidden() && !self.is_folding_to_dock() {
            self.visible = false;
            self.exiting = false;
            self.capsule = None;
            self.morph = 1.0;
            self.morph_from_label = None;
            ops.push(WindowOp::Hide);
            return ops;
        }
        ops.push(WindowOp::Redraw);
        ops
    }
    fn wants_frames(&self, now: Instant) -> bool {
        let copied_active = self.copied_at.is_some_and(|at| {
            now.saturating_duration_since(at) < Duration::from_millis(COPIED_FEEDBACK_MS)
        });
        let height_animating =
            self.capsule.is_none() && !self.is_folding_to_dock() && (self.display_height - self.height).abs() > 0.5;
        let morphing = self.morph < 0.999 || self.capsule_t < 0.999 || self.capsule_status_t < 0.999;
        let folding = self.is_folding_to_dock() && self.fold_morph < 0.999;
        self.transition.is_animating()
            || folding
            || (self.visible
                && (self.capsule.is_some()
                    || morphing
                    || self.view.streaming
                    || copied_active
                    || height_animating))
    }
    fn is_static_transition(&self) -> bool {
        self.exiting && !self.is_folding_to_dock() && self.capsule.is_none() && self.morph >= 0.999
    }
    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        let alpha = if self.is_folding_to_dock() {
            // 挂起折叠前半段保持实感缩小，尾段柔和融出与停靠气泡接力。
            let fade_t = ((self.fold_morph - 0.58) / 0.42).clamp(0.0, 1.0);
            1.0 - ease_in_out_cubic(fade_t)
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
        let h = self.display_height;
        let folding = self.is_folding_to_dock();
        let morphing = self.morph < 0.999 || folding;
        let (panel, radius) = if folding {
            let m = ease_in_out_cubic(self.fold_morph.clamp(0.0, 1.0));
            let target = self.dock_pill_rect(self.exit_motion);
            let lerp = |a: f32, b: f32| a + (b - a) * m;
            (
                Rect::new(
                    lerp(0.0, target.left),
                    lerp(0.0, target.top),
                    lerp(WIDTH, target.right),
                    lerp(h, target.bottom),
                ),
                lerp(RADIUS, DOCK_PILL_RADIUS),
            )
        } else if self.morph < 0.999 {
            let m = ease_in_out_cubic(self.morph.clamp(0.0, 1.0));
            let lerp = |a: f32, b: f32| a + (b - a) * m;
            (
                Rect::new(
                    lerp(self.morph_from.left, 0.0),
                    lerp(self.morph_from.top, 0.0),
                    lerp(self.morph_from.right, WIDTH),
                    lerp(self.morph_from.bottom, h),
                ),
                lerp(self.morph_from_radius, RADIUS),
            )
        } else {
            (Rect::new(0.0, 0.0, WIDTH, h), RADIUS)
        };

        canvas.fill_rounded_rect(panel, radius, self.color(palette.panel, palette.panel_alpha));
        canvas.stroke_rounded_rect(
            Rect::new(panel.left + 0.5, panel.top + 0.5, panel.right - 0.5, panel.bottom - 0.5),
            (radius - 0.5).max(0.0),
            self.color(palette.border, palette.border_alpha),
            Stroke::plain(1.0),
        );
        if morphing {
            canvas.save();
            canvas.clip_rect(panel);
            // 胶囊 → 卡片形变前段：旧胶囊内容平滑淡出，与新卡片自然衔接。
            if !folding && self.morph < 0.42 {
                if let Some((phase, text)) = &self.morph_from_label {
                    let out_alpha = 1.0 - ease_in_out_cubic((self.morph / 0.42).clamp(0.0, 1.0));
                    let elapsed = now.saturating_duration_since(self.epoch).as_secs_f32();
                    self.draw_capsule_contents(canvas, panel, *phase, text, out_alpha, now, elapsed);
                }
            }
        }
        // 挂起收缩尾段或刚从胶囊展开的前段，跳过大卡片内文以保持视觉清透。
        let show_card_body = if folding {
            self.fold_morph < 0.55
        } else if self.morph < 0.999 {
            self.morph >= 0.22
        } else {
            true
        };
        if !show_card_body {
            if morphing {
                canvas.restore();
            }
            return;
        }

        if self.history_open {
            let (back, new_btn, pin, close) = history_header_buttons();
            self.icon_button(canvas, ID_HISTORY_BACK, &BACK_ICON, back, false);
            let title = if self.history_items.is_empty() {
                "历史记录".to_string()
            } else {
                format!("历史记录 · {}", self.history_items.len())
            };
            paint::label(
                canvas,
                &title,
                &paint::label_style(13.5, 600),
                Rect::new(back.right + 6.0, 0.0, new_btn.left - 8.0, HEADER),
                self.color(palette.fg, 0.94),
            );
            self.icon_button(canvas, ID_HISTORY_NEW, &PLUS_ICON, new_btn, false);
            self.icon_button(canvas, ID_PIN, &PIN_ICON, pin, self.view.pinned);
            self.icon_button(canvas, ID_CLOSE, &CLOSE_ICON, close, false);

            // 极轻细线分隔顶栏与历史滚动列表。
            canvas.fill_rounded_rect(
                Rect::new(PAD_X, HEADER - 1.0, WIDTH - PAD_X, HEADER),
                0.0,
                self.color(palette.line, palette.line_alpha * 0.7),
            );

            self.draw_history(canvas);
            self.draw_tooltip(canvas);
        } else {
            // 顶部状态点 + 简洁标题 + 激活上下文小图标 + 纯图标操作区。
            let dot_pos = Point::new(PAD_X + 3.5, HEADER * 0.5);
            let dot_color = if self.view.error.is_some() {
                self.color(palette.err, 1.0)
            } else if self.view.streaming {
                let pulse = 0.55 + 0.45 * ((now.saturating_duration_since(self.epoch).as_secs_f32() * 3.5).sin() * 0.5 + 0.5);
                self.color(palette.accent_text, pulse)
            } else if !self.view.text.is_empty() {
                self.color(palette.green, 0.92)
            } else {
                self.color(palette.faint, 0.7)
            };
            canvas.fill_circle(dot_pos, 3.5, dot_color);

            let (history, fold, pin, close) = header_buttons(self.view.can_fold);
            let right_edge = history
                .or(fold)
                .map(|r| r.left - 8.0)
                .unwrap_or(pin.left - 8.0);
            let title_style = paint::label_style(13.5, 600);
            let badge_reserve = if self.view.has_screen && self.view.vision_supported && self.view.has_web && self.view.web_supported {
                42.0
            } else if (self.view.has_screen && self.view.vision_supported) || (self.view.has_web && self.view.web_supported) {
                24.0
            } else {
                4.0
            };
            let title_left = PAD_X + 14.0;
            let title_max_w = (right_edge - title_left - badge_reserve).max(60.0);
            let title_w = canvas
                .text()
                .layout(&self.view.label, &title_style, title_max_w, HEADER)
                .map(|l| canvas.text().metrics(&l).width)
                .unwrap_or(48.0)
                .min(title_max_w);
            paint::label(
                canvas,
                &self.view.label,
                &title_style,
                Rect::new(title_left, 0.0, title_left + title_w + 4.0, HEADER),
                self.color(palette.fg, 0.94),
            );

            // 标题右侧紧凑纯图标提示（已开启看屏 / 联网）。
            let mut badge_x = title_left + title_w + 8.0;
            if self.view.has_screen && self.view.vision_supported {
                self.draw_icon_sized(
                    canvas,
                    &SCREEN_ICON,
                    Rect::new(badge_x, 0.0, badge_x + 15.0, HEADER),
                    12.5,
                    self.color(palette.accent_text, 0.8),
                );
                badge_x += 18.0;
            }
            if self.view.has_web && self.view.web_supported {
                self.draw_icon_sized(
                    canvas,
                    &GLOBE_ICON,
                    Rect::new(badge_x, 0.0, badge_x + 15.0, HEADER),
                    12.5,
                    self.color(palette.accent_text, 0.8),
                );
            }

            if let Some(history) = history {
                self.icon_button(canvas, ID_HISTORY, &HISTORY_ICON, history, false);
            }
            if let Some(fold) = fold {
                self.icon_button(canvas, ID_FOLD, &FOLD_ICON, fold, false);
            }
            self.icon_button(canvas, ID_PIN, &PIN_ICON, pin, self.view.pinned);
            self.icon_button(canvas, ID_CLOSE, &CLOSE_ICON, close, false);

            if self.scroll.offset() > 1.0 {
                canvas.fill_rounded_rect(
                    Rect::new(PAD_X, HEADER - 1.0, WIDTH - PAD_X, HEADER),
                    0.0,
                    self.color(palette.line, palette.line_alpha * 0.7),
                );
            }

            self.draw_body(canvas, now);
            self.draw_composer(canvas);
            self.draw_tooltip(canvas);
        }

        if morphing {
            canvas.restore();
        }
    }
    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        if !self.visible {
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
            let origin_y = self.body.top - self.history_scroll.offset();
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
        for (idx, (chip, _, _)) in content.citations.iter().enumerate() {
            if let Some(rect) = self.on_screen(*chip) {
                map.push(ID_CITATION_BASE + idx as u16, rect, HitKind::Button);
            }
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
        if self.look.profile != Profile::Css || self.look.glass.is_none() || !self.visible {
            return Vec::new();
        }
        if self.capsule.is_some() {
            let (rect, radius) = self.capsule_rect();
            return vec![Shape::RoundedRect { rect, radius }];
        }
        vec![Shape::RoundedRect {
            rect: Rect::new(0.0, 0.0, WIDTH, self.display_height),
            radius: RADIUS,
        }]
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
    fn right_dock_enter_and_fold_animate_horizontally() {
        let mut model = Answer::<Rc<FakeLayout>>::new(96, &Look::WINDOWS_LEGACY);
        model.apply(
            Command::Show {
                view: view("内容"),
                pointer: (900, 300),
                work: WORK,
                focus: true,
                motion: MotionKind::RightDock,
                open_history: false,
            },
            &cx(&FakeText),
        );
        // 入场首帧从右侧偏移滑入。
        let start = model.animated_bounds();
        assert!(start.x > 900);
        model.transition.advance(1.0);
        assert_eq!(model.animated_bounds().x, 900);

        // 挂起到右侧气泡时启动 360ms 缓入缓出收缩并向右滑出。
        model.apply(Command::Hide(MotionKind::RightDock), &cx(&FakeText));
        assert_eq!(model.fold_morph, 0.0);
        model.on_frame(0.18, &cx(&FakeText));
        assert!(model.animated_bounds().x > 900);
        assert!(model.visible);
        model.on_frame(0.25, &cx(&FakeText));
        assert!(!model.visible);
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
                open_history: false,
            },
            &cx(&FakeText),
        );
        assert!(model.capsule.is_none());
        assert_eq!(model.morph, 0.0);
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
        assert_eq!(model.morph, 1.0);
        model.apply(Command::Hide(MotionKind::Appear), &later);
        assert!(OverlayModel::<FakeText>::is_static_transition(&model));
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
}
