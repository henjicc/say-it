//! 听写胶囊的状态、动画与绘制；窗口副作用由宿主按序执行。
//!
//! 布局窗口固定大小，胶囊与文字框的尺寸变化都在窗口内用弹簧动画绘制，不改窗口几何。
use crate::anim::{ease_out_cubic, Transition};
use crate::canvas::{
    Canvas, FontFamily, ParagraphAlign, TextAlign, TextEngine, TextStyle, TextTint,
};
use crate::geom::{Point, PxRect, Rect, Shape, Stroke};
use crate::look::{Look, Profile, Tone};
use crate::ui::paint::{self, fg};
use crate::ui::{HitKind, HitMap, UiInput, UiPointer};
use crate::window::{Cx, FrameSpec, Ops, OverlayModel, PlacementAnchor, WindowEvent, WindowOp};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

// 与 indicator.rs 的 DEFAULT_INDICATOR_WIDTH/HEIGHT 保持一致。
const LOGICAL_WIDTH: f32 = 460.0;
const LOGICAL_HEIGHT: f32 = 188.0;
// 距主显示器工作区底边的逻辑像素。窗口底部自带 24px 透明内边距，
// -12 让可见内容最终停在任务栏上方约 12px（与 macOS 相对 Dock 的取值同理）。
const OFFSET_Y: f32 = -12.0;
const WRAP_PADDING_BOTTOM: f32 = 24.0;
const STACK_GAP: f32 = 10.0;

const PILL_H: f32 = 34.0;
const PILL_RADIUS: f32 = PILL_H / 2.0;
/// 录音时放得下滚动波形；处理中收窄；可跳过时悬停展开，放下「直接输入」。
const PILL_W_RECORDING: f32 = 96.0;
const PILL_W_PROCESSING: f32 = 84.0;
const PILL_W_HOVER: f32 = 116.0;

const TEXT_MAX_W: f32 = 396.0;
const TEXT_MIN_W: f32 = 96.0;
const TEXT_PAD_X: f32 = 12.0;
const TEXT_PAD_Y: f32 = 8.0;
const TEXT_MAX_LINES: u32 = 3;
const TEXT_RADIUS: f32 = 12.0;
const TEXT_SIZE: f32 = 14.0;
/// 文字框出现时从下方这么远滑入。
const TEXT_ENTER_SLIDE: f32 = 6.0;

/// 通知与剪贴板兜底：和胶囊同高同圆角，宽度跟着文字走；放不下一行时换行变高。
const NOTICE_MAX_W: f32 = 360.0;
const NOTICE_PAD_X: f32 = 14.0;
const NOTICE_PAD_Y: f32 = 8.0;
const NOTICE_ICON: f32 = 16.0;
const NOTICE_ICON_GAP: f32 = 8.0;
const NOTICE_TEXT_SIZE: f32 = 13.0;
const FALLBACK_TEXT: &str = "已复制，请粘贴";

/// 滚动波形：每根柱是一小段时间的音量，新柱从右侧进入、整体连续左移。
const WAVE_BARS: usize = 14;
const WAVE_BAR_W: f32 = 2.0;
const WAVE_BAR_GAP: f32 = 4.0;
const WAVE_MAX_H: f32 = 22.0;
const WAVE_MIN_H: f32 = 2.0;
/// 最左侧这么多根逐渐变淡，表示更早的声音。
const WAVE_FADE_BARS: f32 = 5.0;
/// 固定每 160ms 出一根柱，期间收到的音频块取平均：滚动慢而稳，不随数据节奏抖动。
const WAVE_BAR_S: f32 = 0.16;
/// 柱高映射：分段 RMS 到这个值才满幅。自动增益后正常说话约 0.1，落在半高附近，留出起伏余量。
const WAVE_FULL_RMS: f32 = 0.25;
/// 新柱与上一根的混合比例：相邻柱不会忽高忽低，密集说话时也不刺眼。
const WAVE_NEIGHBOR_SMOOTH: f32 = 0.35;
/// 静音底噪柱高区间（0..1，映射到约 2.8..5.4 DIP）：未开口或停顿时保持极其克制的真实起伏并持续左移，
/// 既像真实麦克风底噪又有明确行进感，与正常说话（8..22 DIP）清晰区分。
const WAVE_AMBIENT_MIN: f32 = 0.04;
const WAVE_AMBIENT_MAX: f32 = 0.17;

/// 处理中：点阵铺满胶囊，用内缩的胶囊形状遮住，一道亮带左右扫过。
const DOT_STEP: f32 = 3.6;
const DOT_MASK_INSET: f32 = 3.5;
const DOT_EDGE_FADE: f32 = 2.2;
const DOT_BASE_R: f32 = 0.65;
const DOT_PEAK_R: f32 = 1.5;
/// 亮带往返的角速度（弧度/秒）。
const SCAN_SPEED: f32 = 2.1;
/// 亮带是宽而柔的高斯（σ 占扫描范围的比例），身后拖一条更长更淡的尾巴。
const SCAN_BAND: f32 = 0.13;
const SCAN_TRAIL: f32 = 4.0;
const SCAN_TRAIL_STRENGTH: f32 = 0.35;

const NOTICE_AUTO_HIDE_MS: u32 = 3500;

/// 出场时从最终位置下方这么远（逻辑像素）淡入滑入；退场反向。
const TRANSITION_SLIDE_PX: f32 = 10.0;

/// 文本新增内容的淡入时长。
const TEXT_FRESH_FADE_S: f32 = 0.18;
/// 只给 ≤10 字符的短追加淡入；长追加直接显示。
const TEXT_FRESH_FADE_MAX_CHARS: usize = 10;
/// 实时识别的中间结果常把末尾改短一行又马上长回来；文字框变大立即跟上，
/// 变小要持续这么久才收，避免框和文字上下来回跳。
const TEXT_SHRINK_HOLD_S: f32 = 0.6;
/// 还在变的预览文字在主前景色与面板底色之间的混合权重：保持高对比度清晰可读，
/// 同时与已定稿文字保留轻柔的层次区分。
const PREVIEW_TEXT_WEIGHT: f32 = 0.85;

/// 听写预览窗（胶囊/文字框）的锚定位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IndicatorPosition {
    /// 固定在当前焦点显示器工作区底部居中（默认）。
    #[default]
    Bottom,
    /// 唤起时锚定在鼠标指针附近，并钳制在所在显示器工作区内。
    Cursor,
}

impl IndicatorPosition {
    pub fn from_str(value: &str) -> Self {
        if value == "cursor" {
            Self::Cursor
        } else {
            Self::Bottom
        }
    }
}

/// 鼠标锚定模式下，可见内容与指针之间的上下留白（逻辑像素）。
const CURSOR_GAP_ABOVE: f32 = 18.0;
const CURSOR_GAP_BELOW: f32 = 24.0;
/// 刚进入录音、尚未量出文字框时用于上方防溢出翻转的保守估算高度（逻辑像素）。
const CURSOR_FALLBACK_TEXT_H: f32 = 40.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Prepare,
    SetState(IndicatorState),
    SetText {
        text: String,
        fade: bool,
        /// 从第几个字起是还会变的预览（正在说的这一句）；`None` 表示整段已定稿。
        /// 预览用浅色画，说完一句、定稿后变成正常颜色，用户能看出在哪里断了句。
        preview_from: Option<usize>,
    },
    SetWaveform {
        level: f32,
        peaks: Vec<f32>,
    },
    /// 更新预览位置与是否显示底部录音波形/处理胶囊（不改变当前可见状态）。
    SetStyle {
        position: IndicatorPosition,
        show_waveform: bool,
    },
    /// 写入唤起瞬间采样的鼠标锚点（含可选屏幕 ID），供 `IndicatorPosition::Cursor` 定位。
    SetCursorAnchor(Option<PlacementAnchor>),
    /// 原生错误/结果通知：自定义文案，自动消失。
    ShowNotice(String),
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndicatorState {
    Recording,
    Processing,
    SmartProcessing,
    Fallback,
    /// 错误/结果通知（原生错误面板）：自定义短文案，几秒后自动消失。
    Notice,
}

impl IndicatorState {
    pub fn from_str(state: &str) -> Option<Self> {
        match state {
            "recording" => Some(Self::Recording),
            "processing" => Some(Self::Processing),
            "smartProcessing" => Some(Self::SmartProcessing),
            "fallback" => Some(Self::Fallback),
            _ => None,
            // Notice 不走 set_indicator_state 字符串通道，由 ShowNotice 命令进入。
        }
    }

    fn is_pill(self) -> bool {
        matches!(
            self,
            Self::Recording | Self::Processing | Self::SmartProcessing
        )
    }
}

/// 胶囊发给应用的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndicatorAction {
    /// 录音中左键点击胶囊：直接结束识别并进入处理。
    Stop,
    /// 智能处理中点击胶囊：跳过大模型，直接输出识别原文。
    SkipSmartProcessing,
    /// 录音、识别、智能处理中右键胶囊：和 Esc 一样立刻取消这次语音输入。
    Cancel,
}

/// 命中表里胶囊本身的编号：录音到智能处理期间只有胶囊响应指针；窗口这时不穿透，
/// 胶囊外的不透明像素（实时文字）只挡住点击、不响应。
const PILL_ID: u16 = 0;

/// 临界阻尼附近的弹簧；子步长积分，帧间隔抖动时也稳定。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    const fn at(x: f32) -> Self {
        Self { x, v: 0.0 }
    }
    fn snap(&mut self, x: f32) {
        *self = Self::at(x);
    }
    fn step(&mut self, target: f32, dt: f32, stiffness: f32, damping: f32) {
        let mut left = dt.clamp(0.0, 0.1);
        while left > 0.0 {
            let h = left.min(1.0 / 240.0);
            let accel = stiffness * (target - self.x) - damping * self.v;
            self.v += accel * h;
            self.x += self.v * h;
            left -= h;
        }
    }
    fn settled(&self, target: f32, epsilon: f32) -> bool {
        (self.x - target).abs() < epsilon && self.v.abs() < epsilon
    }
}

/// 文字框的目标几何：宽度贴合最长一行，高度最多三行，超出时向上滚动。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TextTarget {
    width: f32,
    height: f32,
    scroll: f32,
}

pub struct Indicator<L> {
    state: Option<IndicatorState>,
    text: String,
    /// 已缓存的实时识别文本布局与预计算 UTF-16 偏移：文本滚动/波形动画帧直接复用，零重复排版。
    text_layout: Option<L>,
    text_utf16_len: u32,
    preview_utf16_start: Option<u32>,
    fresh_utf16_start: Option<u32>,
    /// 本段已经显示过的最长文本：中间结果把末尾改短再长回来时，显示过的字不再淡入。
    seen_text: String,
    /// 文本中「新增内容」的起始字符索引，配合 fresh_started 做淡入。
    fresh_from: usize,
    /// 见 `Command::SetText::preview_from`。
    preview_from: Option<usize>,
    fresh_started: Option<Instant>,
    /// 屏幕上的波形柱（最旧在前），比可见数量多一根用于滚入。
    wave_bars: VecDeque<f32>,
    /// 底噪序列号：保证静音时每根新柱都有自然、可复现的轻微起伏。
    wave_seq: u32,
    /// 本根柱周期内收到的音频块柱高之和与块数。
    wave_acc_sum: f32,
    wave_acc_count: u32,
    /// 0..1：当前柱向左滚过的比例。
    wave_scroll: f32,
    /// 处理中扫描动画的时间轴。
    scan_t: f32,
    pill_w: Spring,
    pill_h: Spring,
    /// 0 = 录音波形，1 = 处理中点阵。
    morph: Spring,
    /// 0 = 胶囊内容（波形、点阵），1 = 通知内容（图标和一句话）；两者在同一块面板里交叉淡化。
    notice: Spring,
    hover: Spring,
    hovering: bool,
    /// 宿主能把指针事件交给胶囊时才允许点击跳过（Windows）；否则始终点击穿透。
    clickable: bool,
    interactive: bool,
    position: IndicatorPosition,
    show_waveform: bool,
    cursor_anchor: Option<PlacementAnchor>,
    text_target: TextTarget,
    /// 最近一次量出的几何；比 `text_target` 小时，从 `text_shrink_since` 起等满保持时间才收。
    text_measured: TextTarget,
    text_shrink_since: Option<Instant>,
    text_w: Spring,
    text_h: Spring,
    text_scroll: Spring,
    text_alpha: Spring,
    /// 通知内容：一句话，以及是警告（红色三角）还是提示（灰色对勾）。切走后保留到淡出结束。
    notice_text: String,
    notice_layout: Option<L>,
    notice_warn: bool,
    /// 通知面板的宽高，在显示时按文字量好。
    notice_size: (f32, f32),
    /// 悬停「直接输入」文字缓存（布局 + 宽度）。
    skip_hint_layout: Option<(L, f32)>,
    dpi: u32,
    transition: Transition,
    notice_deadline: Option<Instant>,
    look: Look,
}

impl<L> Indicator<L> {
    pub fn new(look: &Look) -> Self {
        let mut this = Self {
            state: None,
            text: String::new(),
            text_layout: None,
            text_utf16_len: 0,
            preview_utf16_start: None,
            fresh_utf16_start: None,
            seen_text: String::new(),
            fresh_from: 0,
            preview_from: None,
            fresh_started: None,
            wave_bars: VecDeque::with_capacity(WAVE_BARS + 1),
            wave_seq: 0,
            wave_acc_sum: 0.0,
            wave_acc_count: 0,
            wave_scroll: 0.0,
            scan_t: 0.0,
            pill_w: Spring::at(PILL_W_RECORDING),
            pill_h: Spring::at(PILL_H),
            morph: Spring::at(0.0),
            notice: Spring::at(0.0),
            hover: Spring::at(0.0),
            hovering: false,
            clickable: false,
            interactive: false,
            position: IndicatorPosition::Bottom,
            show_waveform: true,
            cursor_anchor: None,
            text_target: TextTarget::default(),
            text_measured: TextTarget::default(),
            text_shrink_since: None,
            text_w: Spring::at(0.0),
            text_h: Spring::at(0.0),
            text_scroll: Spring::at(0.0),
            text_alpha: Spring::at(0.0),
            notice_text: String::new(),
            notice_layout: None,
            notice_warn: false,
            notice_size: (PILL_H, PILL_H),
            skip_hint_layout: None,
            dpi: 96,
            transition: Transition::new(false),
            notice_deadline: None,
            look: *look,
        };
        this.reset_wave();
        this
    }
    /// 宿主接通了指针事件：智能处理中允许点击胶囊跳过。
    pub fn clickable(mut self) -> Self {
        self.clickable = true;
        self
    }
    /// 建窗时写入已保存的预览位置与波形开关，避免首帧闪烁。
    pub fn set_initial_style(&mut self, position: IndicatorPosition, show_waveform: bool) {
        self.position = position;
        self.show_waveform = show_waveform;
    }
    fn reset_wave(&mut self) {
        self.wave_bars.clear();
        self.wave_seq = 0;
        let mut previous = ambient_bar_level(0);
        for _ in 0..=WAVE_BARS {
            let target = ambient_bar_level(self.wave_seq);
            self.wave_seq = self.wave_seq.wrapping_add(1);
            let value = previous * WAVE_NEIGHBOR_SMOOTH + target * (1.0 - WAVE_NEIGHBOR_SMOOTH);
            previous = value;
            self.wave_bars.push_back(value);
        }
        self.wave_acc_sum = 0.0;
        self.wave_acc_count = 0;
        self.wave_scroll = 0.0;
    }
    fn reset_text_geometry(&mut self) {
        self.text_target = TextTarget::default();
        self.text_measured = TextTarget::default();
        self.text_shrink_since = None;
    }
    fn clear_content(&mut self) {
        self.state = None;
        self.text = String::new();
        self.text_layout = None;
        self.text_utf16_len = 0;
        self.preview_utf16_start = None;
        self.fresh_utf16_start = None;
        self.seen_text = String::new();
        self.notice_text = String::new();
        self.notice_layout = None;
        self.skip_hint_layout = None;
        self.reset_text_geometry();
        self.text_alpha.snap(0.0);
        self.reset_wave();
        self.hovering = false;
        self.hover.snap(0.0);
    }
    /// 录音与智能处理支持左键点击（分别结束识别、跳过整理），悬停时显示手形光标；
    /// 只有智能处理中才在悬停时展开胶囊显示「直接输入」。
    fn allows_left_click(&self) -> bool {
        matches!(
            self.state,
            Some(IndicatorState::Recording | IndicatorState::SmartProcessing)
        )
    }
    fn shows_skip_hint(&self) -> bool {
        self.hovering && self.state == Some(IndicatorState::SmartProcessing)
    }
    /// 录音、识别、智能处理中且显示胶囊时接收指针（右键取消；录音左键结束、智能处理左键跳过）；
    /// 隐藏波形胶囊或处于通知等状态时保持点击穿透，避免在鼠标附近挡住点击。
    fn sync_interactive(&mut self, ops: &mut Ops<IndicatorAction>) {
        let want = self.clickable
            && self.show_waveform
            && self.state.is_some_and(IndicatorState::is_pill);
        if !self.allows_left_click() {
            self.hovering = false;
        }
        if want != self.interactive {
            self.interactive = want;
            ops.push(WindowOp::SetInteractive(want));
        }
    }
    /// 是否绘制底部面板（录音波形/处理中点阵胶囊，或通知/剪贴板兜底面板）。
    fn shows_pill_surface(&self) -> bool {
        self.show_waveform || self.notice.x > 0.01 || self.shows_notice()
    }
    /// 是否存在仍在持续推进的胶囊动效（波形滚动或处理中扫描）。
    fn pill_animating(&self) -> bool {
        self.show_waveform && self.state.is_some_and(IndicatorState::is_pill)
    }
    fn visible_content_height(&self) -> f32 {
        let bottom = Self::content_bottom();
        let mut top = bottom;
        if self.shows_pill_surface() {
            top = top.min(self.pill_rect().top);
        }
        if self.notice.x > 0.01 {
            top = top.min(bottom - self.notice_size.1);
        }
        if self.text_alpha.x > 0.01 {
            top = top.min(self.text_rect().top);
        }
        if top < bottom {
            bottom - top
        } else {
            CURSOR_FALLBACK_TEXT_H
        }
    }
    fn begin_exit(&mut self) -> Ops<IndicatorAction> {
        self.notice_deadline = None;
        let mut ops = Vec::new();
        if !self.transition.hide() {
            self.clear_content();
            ops.push(WindowOp::Hide);
        }
        self.hovering = false;
        if self.interactive {
            self.interactive = false;
            ops.push(WindowOp::SetInteractive(false));
        }
        ops
    }
    fn shows_notice(&self) -> bool {
        matches!(
            self.state,
            Some(IndicatorState::Fallback | IndicatorState::Notice)
        )
    }
    fn notice_target(&self) -> f32 {
        if self.shows_notice() {
            1.0
        } else {
            0.0
        }
    }
    fn pill_h_target(&self) -> f32 {
        if self.shows_notice() {
            self.notice_size.1
        } else {
            PILL_H
        }
    }
    fn pill_target(&self) -> f32 {
        match self.state {
            Some(IndicatorState::Fallback | IndicatorState::Notice) => self.notice_size.0,
            Some(IndicatorState::Recording) | None => PILL_W_RECORDING,
            _ if self.shows_skip_hint() => PILL_W_HOVER,
            _ => PILL_W_PROCESSING,
        }
    }
    fn morph_target(&self) -> f32 {
        match self.state {
            Some(IndicatorState::Processing | IndicatorState::SmartProcessing) => 1.0,
            _ => 0.0,
        }
    }
    /// 实时文字只在录音时显示；处理中收起，只留胶囊。
    fn text_visible(&self) -> bool {
        !self.text.is_empty() && self.state == Some(IndicatorState::Recording)
    }
    /// 隐藏后重新出现时不从旧尺寸动画过来，直接落在目标上。
    fn snap_geometry(&mut self) {
        self.pill_w.snap(self.pill_target());
        self.pill_h.snap(self.pill_h_target());
        self.morph.snap(self.morph_target());
        self.notice.snap(self.notice_target());
        self.hover.snap(0.0);
    }
    fn measure_text<T: TextEngine<Layout = L>>(&mut self, text: &T, now: Instant) {
        if self.text.is_empty() {
            self.text_layout = None;
            return;
        }
        let inner = TEXT_MAX_W - TEXT_PAD_X * 2.0;
        let Some(layout) = text.layout(&self.text, &text_style(TEXT_SIZE, false), inner, 10_000.0)
        else {
            self.text_layout = None;
            return;
        };
        let metrics = text.metrics(&layout);
        self.text_layout = Some(layout);
        let lines = metrics.line_count.max(1);
        let line_h = metrics.height / lines as f32;
        let visible = lines.min(TEXT_MAX_LINES);
        let measured = TextTarget {
            width: (metrics.width + TEXT_PAD_X * 2.0).clamp(TEXT_MIN_W, TEXT_MAX_W),
            height: visible as f32 * line_h + TEXT_PAD_Y * 2.0,
            scroll: (lines - visible) as f32 * line_h,
        };
        let previous = std::mem::replace(&mut self.text_measured, measured);
        if self.text_alpha.x < 0.05 {
            self.text_target = measured;
            self.text_shrink_since = None;
            self.text_w.snap(measured.width);
            self.text_h.snap(measured.height);
            self.text_scroll.snap(measured.scroll);
            return;
        }
        let current = self.text_target;
        self.text_target = TextTarget {
            width: current.width.max(measured.width),
            height: current.height.max(measured.height),
            scroll: current.scroll.max(measured.scroll),
        };
        // 量出的尺寸又变了就重新计时：收拢到的必须是持续了保持时间的那个尺寸。
        self.text_shrink_since = if self.text_target == measured {
            None
        } else if measured != previous {
            Some(now)
        } else {
            self.text_shrink_since.or(Some(now))
        };
    }
    /// 缓存通知面板尺寸与最终文字布局，避免通知淡入淡出和面板展开动画每帧重复排版。
    fn layout_notice<T: TextEngine<Layout = L>>(&mut self, text: &T) {
        let (size, layout) = build_notice_layout(text, &self.notice_text);
        self.notice_size = size;
        self.notice_layout = layout;
    }
    fn fallback_text(&self) -> &'static str {
        self.look.locale.tr(FALLBACK_TEXT, "已複製，請貼上", "Copied — paste to insert")
    }
    fn skip_hint_text(&self) -> &'static str {
        self.look.locale.tr("直接输入", "直接輸入", "Insert raw")
    }
    fn ensure_skip_hint_layout<T: TextEngine<Layout = L>>(&mut self, text: &T) {
        if self.skip_hint_layout.is_some() {
            return;
        }
        if let Some(layout) = text.layout(self.skip_hint_text(), &text_style(12.0, false), 200.0, 40.0) {
            let width = text.metrics(&layout).width;
            self.skip_hint_layout = Some((layout, width));
        }
    }
    /// 变小的几何保持够久仍未长回来，才真正收拢。
    fn settle_text_shrink(&mut self, now: Instant) {
        if self.text_shrink_since.is_some_and(|since| {
            now.saturating_duration_since(since).as_secs_f32() >= TEXT_SHRINK_HOLD_S
        }) {
            self.text_target = self.text_measured;
            self.text_shrink_since = None;
        }
    }
    /// 记入本根柱周期：分段 RMS 取平均后按留有余量的曲线映射。
    fn push_wave_chunk(&mut self, level: f32, peaks: &[f32]) {
        let rms = if peaks.is_empty() {
            level
        } else {
            peaks.iter().sum::<f32>() / peaks.len() as f32
        };
        self.wave_acc_sum += bar_level(rms);
        self.wave_acc_count += 1;
    }
    /// 到出柱时刻：周期内的平均与底噪取较大值并和上一根平滑混合后持续左移，
    /// 静音或麦克风尚未送来首个块时仍保持轻微自然的底噪起伏与连续行进感。
    fn advance_wave(&mut self, dt: f32) {
        self.wave_scroll += dt.clamp(0.0, 0.5) / WAVE_BAR_S;
        let mut steps = 0;
        while self.wave_scroll >= 1.0 && steps < 4 {
            let ambient = ambient_bar_level(self.wave_seq);
            self.wave_seq = self.wave_seq.wrapping_add(1);
            let target = if self.wave_acc_count > 0 {
                let raw = self.wave_acc_sum / self.wave_acc_count as f32;
                self.wave_acc_sum = 0.0;
                self.wave_acc_count = 0;
                raw.max(ambient)
            } else {
                ambient
            };
            let previous = self.wave_bars.back().copied().unwrap_or(ambient);
            let next = previous * WAVE_NEIGHBOR_SMOOTH + target * (1.0 - WAVE_NEIGHBOR_SMOOTH);
            self.wave_bars.pop_front();
            self.wave_bars.push_back(next);
            self.wave_scroll -= 1.0;
            steps += 1;
        }
        if self.wave_scroll >= 1.0 {
            self.wave_scroll = 0.999;
        }
    }
    /// 每帧推进全部动画。
    fn tick_animations(&mut self, dt: f32, now: Instant) {
        self.settle_text_shrink(now);
        if self.show_waveform && self.state == Some(IndicatorState::Recording) {
            self.advance_wave(dt);
        }
        if self.show_waveform && (self.morph.x > 0.001 || self.morph_target() > 0.0) {
            self.scan_t += dt;
        }
        self.pill_w.step(self.pill_target(), dt, 260.0, 28.0);
        self.pill_h.step(self.pill_h_target(), dt, 260.0, 28.0);
        self.morph.step(self.morph_target(), dt, 150.0, 22.0);
        self.notice.step(self.notice_target(), dt, 220.0, 28.0);
        let hover = if self.shows_skip_hint() { 1.0 } else { 0.0 };
        self.hover.step(hover, dt, 320.0, 30.0);
        let alpha = if self.text_visible() { 1.0 } else { 0.0 };
        self.text_alpha.step(alpha, dt, 220.0, 28.0);
        self.text_w.step(self.text_target.width, dt, 240.0, 30.0);
        self.text_h.step(self.text_target.height, dt, 240.0, 30.0);
        self.text_scroll.step(self.text_target.scroll, dt, 200.0, 28.0);
        if self.fresh_started.is_some_and(|start| {
            now.saturating_duration_since(start).as_secs_f32() >= TEXT_FRESH_FADE_S
        }) {
            self.fresh_started = None;
        }
    }
    fn springs_settled(&self) -> bool {
        let text_alpha = if self.text_visible() { 1.0 } else { 0.0 };
        let hover = if self.shows_skip_hint() { 1.0 } else { 0.0 };
        self.pill_w.settled(self.pill_target(), 0.05)
            && self.pill_h.settled(self.pill_h_target(), 0.05)
            && self.morph.settled(self.morph_target(), 0.002)
            && self.notice.settled(self.notice_target(), 0.002)
            && self.hover.settled(hover, 0.002)
            && self.text_alpha.settled(text_alpha, 0.002)
            && self.text_w.settled(self.text_target.width, 0.05)
            && self.text_h.settled(self.text_target.height, 0.05)
            && self.text_scroll.settled(self.text_target.scroll, 0.05)
            && self.text_shrink_since.is_none()
    }

    /// 文本新增部分的淡入进度（1.0 = 已完成/无新增）。
    fn fresh_alpha(&self, now: Instant) -> f32 {
        self.fresh_started
            .map(|start| {
                let elapsed = now.saturating_duration_since(start).as_secs_f32();
                let t = (elapsed / TEXT_FRESH_FADE_S).min(1.0);
                ease_out_cubic(t)
            })
            .unwrap_or(1.0)
    }
    fn content_bottom() -> f32 {
        LOGICAL_HEIGHT - WRAP_PADDING_BOTTOM
    }
    fn pill_rect(&self) -> Rect {
        let width = self.pill_w.x;
        let bottom = Self::content_bottom();
        Rect::new(
            (LOGICAL_WIDTH - width) / 2.0,
            bottom - self.pill_h.x,
            (LOGICAL_WIDTH + width) / 2.0,
            bottom,
        )
    }
    fn pill_radius(&self) -> f32 {
        PILL_RADIUS.min(self.pill_h.x / 2.0)
    }
    fn text_rect(&self) -> Rect {
        let width = self.text_w.x;
        let anchor_bottom = if self.shows_pill_surface() {
            self.pill_rect().top - STACK_GAP
        } else {
            Self::content_bottom()
        };
        let bottom = anchor_bottom + (1.0 - self.text_alpha.x) * TEXT_ENTER_SLIDE;
        Rect::new(
            (LOGICAL_WIDTH - width) / 2.0,
            bottom - self.text_h.x,
            (LOGICAL_WIDTH + width) / 2.0,
            bottom,
        )
    }
}

impl<T: TextEngine> OverlayModel<T> for Indicator<T::Layout> {
    type Command = Command;
    type Action = IndicatorAction;
    type Pointer = UiPointer<IndicatorAction>;

    fn apply(&mut self, command: Command, cx: &Cx<'_, T>) -> Ops<IndicatorAction> {
        match command {
            Command::Prepare => {
                self.notice_deadline = None;
                self.text.clear();
                self.text_layout = None;
                self.text_utf16_len = 0;
                self.preview_utf16_start = None;
                self.fresh_utf16_start = None;
                self.seen_text.clear();
                self.reset_text_geometry();
                self.fresh_from = 0;
                self.fresh_started = None;
                self.reset_wave();
                Vec::new()
            }
            Command::SetState(state) => {
                self.notice_deadline = None;
                let reappearing = self.transition.is_fully_hidden() || self.state.is_none();
                self.state = Some(state);
                if state == IndicatorState::Fallback {
                    // 实时文字留着，随文字框一起淡出；下一次听写开始前由 Prepare 清掉。
                    self.reset_wave();
                    self.notice_text = self.fallback_text().into();
                    self.notice_warn = false;
                    self.layout_notice(cx.text);
                }
                if reappearing {
                    self.snap_geometry();
                }
                self.transition.show();
                let mut ops = vec![WindowOp::Redraw, WindowOp::RaiseTopmost];
                self.sync_interactive(&mut ops);
                ops
            }
            Command::SetText { text, fade, preview_from } => {
                // 只有短追加或显式换新才淡入；修订已有内容直接替换。追加按本段显示过的最长文本算，
                // 末尾先被改短、再长回原样的字不算新字。
                let char_count = text.chars().count();
                let fresh_from = if fade {
                    0
                } else if text.starts_with(&self.seen_text) {
                    self.seen_text.chars().count()
                } else if self.seen_text.starts_with(&text) {
                    char_count
                } else {
                    usize::MAX
                };
                if fade || !self.seen_text.starts_with(&text) {
                    self.seen_text.clone_from(&text);
                }
                let fresh_len = if fresh_from == usize::MAX {
                    usize::MAX
                } else {
                    char_count.saturating_sub(fresh_from)
                };
                self.fresh_from = fresh_from;
                self.fresh_started =
                    (fresh_len > 0 && fresh_len <= TEXT_FRESH_FADE_MAX_CHARS).then_some(cx.now);
                self.preview_from = preview_from.filter(|from| *from < char_count);
                self.text_utf16_len = text.encode_utf16().count() as u32;
                self.preview_utf16_start = self
                    .preview_from
                    .map(|from| utf16_offset(&text, from))
                    .filter(|start| *start < self.text_utf16_len);
                self.fresh_utf16_start = (self.fresh_from < char_count)
                    .then(|| utf16_offset(&text, self.fresh_from))
                    .filter(|start| *start < self.text_utf16_len);
                self.text = text;
                self.measure_text(cx.text, cx.now);
                if self.state.is_some() {
                    vec![WindowOp::Redraw]
                } else {
                    Vec::new()
                }
            }
            Command::SetWaveform { level, peaks } => {
                self.push_wave_chunk(level, &peaks);
                Vec::new()
            }
            Command::SetStyle {
                position,
                show_waveform,
            } => {
                self.position = position;
                self.show_waveform = show_waveform;
                if !show_waveform {
                    self.hovering = false;
                    self.hover.snap(0.0);
                }
                let mut ops = Vec::new();
                self.sync_interactive(&mut ops);
                if self.state.is_some() {
                    ops.push(WindowOp::Redraw);
                }
                ops
            }
            Command::SetCursorAnchor(anchor) => {
                self.cursor_anchor = anchor;
                Vec::new()
            }
            Command::ShowNotice(text) => {
                self.fresh_from = 0;
                self.fresh_started = None;
                self.reset_wave();
                self.notice_text = text;
                self.notice_warn = true;
                self.layout_notice(cx.text);
                let reappearing = self.transition.is_fully_hidden() || self.state.is_none();
                self.state = Some(IndicatorState::Notice);
                if reappearing {
                    self.snap_geometry();
                }
                self.transition.show();
                self.notice_deadline =
                    Some(cx.now + Duration::from_millis(NOTICE_AUTO_HIDE_MS as u64));
                let mut ops = vec![WindowOp::Redraw, WindowOp::RaiseTopmost];
                self.sync_interactive(&mut ops);
                ops
            }
            Command::Hide => self.begin_exit(),
        }
    }
    fn input(&mut self, input: UiInput, _: &Cx<'_, T>) -> Ops<IndicatorAction> {
        let mut ops = vec![WindowOp::Redraw];
        match input {
            UiInput::Hover(button) => {
                self.hovering = button.is_some() && self.interactive && self.allows_left_click();
            }
            UiInput::Press(_)
            | UiInput::PointPress { .. }
            | UiInput::PointDrag { .. }
            | UiInput::PointRelease { .. }
            | UiInput::PointCancel { .. } => return Vec::new(),
            // 点击后立刻切到处理中给出反馈，不等应用回传。
            UiInput::Click(_) => {
                let action = match self.state {
                    Some(IndicatorState::Recording) => IndicatorAction::Stop,
                    Some(IndicatorState::SmartProcessing) => IndicatorAction::SkipSmartProcessing,
                    _ => return Vec::new(),
                };
                self.state = Some(IndicatorState::Processing);
                self.sync_interactive(&mut ops);
                ops.push(WindowOp::Action(action));
            }
            UiInput::RightClick(_) => {
                if !self.state.is_some_and(IndicatorState::is_pill) {
                    return Vec::new();
                }
                let mut ops = self.begin_exit();
                ops.push(WindowOp::Action(IndicatorAction::Cancel));
                return ops;
            }
        }
        ops
    }
    fn window_event(&mut self, event: WindowEvent, cx: &Cx<'_, T>) -> Ops<IndicatorAction> {
        if let WindowEvent::DpiChanged { dpi, .. } = event {
            if dpi != 0 {
                self.dpi = dpi;
            }
            return vec![WindowOp::Redraw];
        }
        if event == WindowEvent::AreaChanged && self.state.is_some() {
            self.dpi = cx.dpi;
            return vec![WindowOp::Redraw];
        }
        Vec::new()
    }
    fn set_look(&mut self, look: &Look) -> Ops<IndicatorAction> {
        if self.look.locale != look.locale {
            self.skip_hint_layout = None;
        }
        self.look = *look;
        vec![WindowOp::Redraw]
    }
    fn on_frame(&mut self, dt: f32, cx: &Cx<'_, T>) -> Ops<IndicatorAction> {
        let mut ops = if self
            .notice_deadline
            .is_some_and(|deadline| deadline <= cx.now)
        {
            self.begin_exit()
        } else {
            Vec::new()
        };
        self.tick_animations(dt, cx.now);
        let (_, finished) = self.transition.tick(cx.now);
        if finished && self.transition.is_fully_hidden() {
            self.clear_content();
            ops.push(WindowOp::Hide);
        }
        ops.push(WindowOp::Redraw);
        ops
    }
    /// 录音波形与处理中扫描持续动画（仅在显示波形胶囊时）；其余状态只在弹簧、淡入或入退场未完成时要帧。
    /// 通知静止倒计时交给 `next_wakeup` 一次性唤醒，不在等待期间 60~120fps 空转。
    fn wants_frames(&self, _: Instant) -> bool {
        self.transition.is_animating()
            || self.pill_animating()
            || self.fresh_started.is_some()
            || (self.state.is_some() && !self.springs_settled())
    }
    fn next_wakeup(&self, _: Instant) -> Option<Instant> {
        self.notice_deadline
    }
    /// 非连续动画状态且弹簧与文字淡入都落定时，入退场仅改窗口位移与整窗透明度，宿主可直接零重绘合成。
    fn is_static_transition(&self) -> bool {
        self.transition.is_animating()
            && !self.pill_animating()
            && self.fresh_started.is_none()
            && self.springs_settled()
    }
    fn placement_anchor(&self) -> Option<PlacementAnchor> {
        (self.position == IndicatorPosition::Cursor)
            .then_some(self.cursor_anchor)
            .flatten()
    }
    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        self.state?;
        if self.hover.x > 0.01 || self.shows_skip_hint() {
            self.ensure_skip_hint_layout(cx.text);
        }
        let dpi = cx.dpi;
        self.dpi = dpi;
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let width = (LOGICAL_WIDTH * scale).round() as i32;
        let height = (LOGICAL_HEIGHT * scale).round() as i32;
        let (x, y) = match (self.position, self.cursor_anchor) {
            (IndicatorPosition::Cursor, Some(anchor)) => {
                let (cursor_x, cursor_y) = anchor.px;
                let content_bottom_px = height - (WRAP_PADDING_BOTTOM * scale).round() as i32;
                let content_h_px = (self.visible_content_height() * scale).round() as i32;
                let content_top_offset = content_bottom_px - content_h_px;
                let raw_x = cursor_x - width / 2;
                let above_y = cursor_y - (CURSOR_GAP_ABOVE * scale).round() as i32 - content_bottom_px;
                // 上方能放下可见内容时，允许透明留白跨过工作区顶边，避免把胶囊推到指针上。
                let y = if above_y + content_top_offset < cx.area.y {
                    (cursor_y + (CURSOR_GAP_BELOW * scale).round() as i32 - content_top_offset)
                        .max(cx.area.y)
                } else {
                    above_y
                };
                let max_x = (cx.area.right() - width).max(cx.area.x);
                let max_y = (cx.area.bottom() - height).max(cx.area.y);
                (raw_x.clamp(cx.area.x, max_x), y.min(max_y))
            }
            _ => (
                cx.area.x + (cx.area.width - width) / 2,
                cx.area.bottom() - height - (OFFSET_Y * scale).round() as i32,
            ),
        };
        let visual = self.transition.visual();
        let slide = ((1.0 - visual) * TRANSITION_SLIDE_PX * scale).round() as i32;
        Some(FrameSpec {
            bounds: PxRect::new(x, y + slide, width, height),
            dpi,
            alpha: visual,
        })
    }
    fn draw<C: Canvas<Text = T>>(&self, canvas: &mut C, now: Instant) {
        self.draw_content(canvas, now);
    }
    fn dirty_bounds(&self) -> Option<Rect> {
        self.state?;
        let mut rect: Option<Rect> = None;
        let mut include = |r: Rect| {
            rect = Some(match rect {
                Some(existing) => union_rect(existing, r),
                None => r,
            });
        };
        if self.shows_pill_surface() {
            include(self.pill_rect());
        }
        if self.text_alpha.x > 0.01 {
            include(self.text_rect());
        }
        if self.notice.x > 0.01 {
            let (width, height) = self.notice_size;
            let bottom = Self::content_bottom();
            include(Rect::new(
                (LOGICAL_WIDTH - width) / 2.0,
                bottom - height,
                (LOGICAL_WIDTH + width) / 2.0,
                bottom,
            ));
        }
        let rect = rect?;
        const MARGIN: f32 = 2.0;
        Some(Rect::new(
            (rect.left - MARGIN).max(0.0),
            (rect.top - MARGIN).max(0.0),
            (rect.right + MARGIN).min(LOGICAL_WIDTH),
            (rect.bottom + MARGIN).min(LOGICAL_HEIGHT),
        ))
    }
    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        if self.interactive && self.show_waveform && self.transition.visual() > 0.5 {
            let pill = self.pill_rect();
            map.push(
                PILL_ID,
                Rect::new(pill.left - 2.0, pill.top - 2.0, pill.right + 2.0, pill.bottom + 2.0),
                HitKind::Button,
            );
        }
        // 可点区域消失后也要报出模型仍认定的悬停，指针层才会把它清掉。
        map.set_hover(self.hovering.then_some(PILL_ID));
        map
    }
    fn glass(&self) -> Vec<Shape> {
        if self.look.profile != Profile::Css || self.look.glass.is_none() {
            return Vec::new();
        }
        if self.state.is_none() {
            return Vec::new();
        }
        let mut shapes = Vec::new();
        if self.shows_pill_surface() {
            shapes.push(Shape::RoundedRect {
                rect: self.pill_rect(),
                radius: self.pill_radius(),
            });
        }
        if self.text_alpha.x > 0.01 {
            shapes.push(Shape::RoundedRect {
                rect: self.text_rect(),
                radius: TEXT_RADIUS,
            });
        }
        shapes
    }
}

impl<L> Indicator<L> {
    /// 一块面板承载全部状态：宽高用弹簧过渡，胶囊内容与通知内容交叉淡化。
    fn draw_content<T: TextEngine<Layout = L>, C: Canvas<Text = T>>(
        &self,
        canvas: &mut C,
        now: Instant,
    ) {
        if self.state.is_none() {
            return;
        }
        if self.text_alpha.x > 0.01 {
            self.draw_text_box(canvas, now);
        }
        if !self.shows_pill_surface() {
            return;
        }
        let pill = self.pill_rect();
        paint::panel(canvas, &self.look, pill, self.pill_radius(), 1.0, self.hover.x);
        let notice = self.notice.x.clamp(0.0, 1.0);
        let content = (1.0 - self.hover.x.clamp(0.0, 1.0)) * (1.0 - notice);
        if self.show_waveform {
            let morph = self.morph.x.clamp(0.0, 1.0);
            if morph < 0.999 {
                self.draw_waveform(canvas, pill, (1.0 - morph) * content, 1.0 - morph);
            }
            if morph > 0.001 {
                self.draw_scan(canvas, pill, morph * content);
            }
            if self.hover.x > 0.01 {
                self.draw_skip_hint(canvas, pill, self.hover.x.clamp(0.0, 1.0) * (1.0 - notice));
            }
        }
        if notice > 0.01 {
            self.draw_notice(canvas, pill, notice);
        }
    }
    fn draw_text_box<T: TextEngine<Layout = L>, C: Canvas<Text = T>>(
        &self,
        canvas: &mut C,
        now: Instant,
    ) {
        let alpha = self.text_alpha.x.clamp(0.0, 1.0);
        let rect = self.text_rect();
        paint::panel(canvas, &self.look, rect, TEXT_RADIUS, alpha, 0.0);
        if self.text.is_empty() {
            return;
        }
        // 复用 SetText 时缓存好的排版，动画和滚动帧不再触发平台文字排版。
        let Some(layout) = self.text_layout.as_ref() else {
            return;
        };
        let fade = self.fresh_alpha(now);
        // 绘制只支持一段换色：有预览时预览整段按高可读混合色绘制、不再淡入，否则预览每次更新都会整段闪一下。
        let tint = if let Some(utf16_start) = self.preview_utf16_start {
            Some(TextTint {
                utf16_start,
                utf16_len: self.text_utf16_len - utf16_start,
                color: paint::fg_on_panel(&self.look, PREVIEW_TEXT_WEIGHT, alpha),
            })
        } else if fade < 1.0 {
            self.fresh_utf16_start.map(|utf16_start| TextTint {
                utf16_start,
                utf16_len: self.text_utf16_len - utf16_start,
                color: fg(&self.look, fade * alpha),
            })
        } else {
            None
        };
        let inner = Rect::new(
            rect.left + TEXT_PAD_X,
            rect.top + TEXT_PAD_Y,
            rect.right - TEXT_PAD_X,
            rect.bottom - TEXT_PAD_Y,
        );
        canvas.save();
        canvas.clip_rect(inner);
        canvas.draw_text(
            layout,
            Point::new(inner.left, inner.top - self.text_scroll.x),
            fg(&self.look, alpha),
            tint,
        );
        canvas.restore();
    }
    /// 录音：柱子连续左移，最左侧几根渐隐；高度随 `shrink` 收向中线，过渡到点阵。
    fn draw_waveform<C: Canvas>(&self, canvas: &mut C, pill: Rect, alpha: f32, shrink: f32) {
        if alpha < 0.01 {
            return;
        }
        let step = WAVE_BAR_W + WAVE_BAR_GAP;
        let span = WAVE_BARS as f32 * step - WAVE_BAR_GAP;
        let center_x = (pill.left + pill.right) / 2.0;
        let center_y = (pill.top + pill.bottom) / 2.0;
        let left = center_x - span / 2.0;
        let clip = Rect::new(
            pill.left + PILL_RADIUS * 0.5,
            pill.top,
            pill.right - PILL_RADIUS * 0.5,
            pill.bottom,
        );
        canvas.save();
        canvas.clip_rect(clip);
        for (index, level) in self.wave_bars.iter().enumerate() {
            let x = left + (index as f32 - self.wave_scroll) * step;
            let fade = ((x - left + step) / (WAVE_FADE_BARS * step)).clamp(0.0, 1.0);
            let height =
                (WAVE_MIN_H + level.clamp(0.0, 1.0) * (WAVE_MAX_H - WAVE_MIN_H)) * shrink;
            let height = height.max(WAVE_BAR_W);
            let bar_color = if self.look.theme.tone == Tone::Light {
                paint::accent(&self.look, alpha * (0.4 + 0.6 * fade))
            } else {
                fg(&self.look, alpha * (0.35 + 0.65 * fade))
            };
            canvas.fill_rounded_rect(
                Rect::new(
                    x,
                    center_y - height / 2.0,
                    x + WAVE_BAR_W,
                    center_y + height / 2.0,
                ),
                WAVE_BAR_W / 2.0,
                bar_color,
            );
        }
        canvas.restore();
    }
    /// 处理中：点阵铺满胶囊、由内缩的胶囊形状遮住（点不碰描边），亮带左右往返并拖着渐淡的尾巴。
    fn draw_scan<C: Canvas>(&self, canvas: &mut C, pill: Rect, alpha: f32) {
        if alpha < 0.01 {
            return;
        }
        let width = pill.width();
        let height = pill.height();
        let center_x = (pill.left + pill.right) / 2.0;
        let center_y = (pill.top + pill.bottom) / 2.0;
        let mask_r = height / 2.0 - DOT_MASK_INSET;
        let straight = width / 2.0 - height / 2.0;
        let cols = (width / DOT_STEP).ceil() as i32 + 1;
        let rows = (height / DOT_STEP).ceil() as i32 + 1;
        let start_x = center_x - (cols - 1) as f32 * DOT_STEP / 2.0;
        let start_y = center_y - (rows - 1) as f32 * DOT_STEP / 2.0;
        let band_left = pill.left + DOT_MASK_INSET + 1.5;
        let band_right = pill.right - DOT_MASK_INSET - 1.5;
        let phase = self.scan_t * SCAN_SPEED;
        let sweep = phase.sin() * 0.5 + 0.5;
        // 尾巴强度随速度变化：折返点速度为零、尾巴恰好消失，换到另一侧时不会闪。
        let velocity = phase.cos();
        let direction = velocity.signum();
        let trail_strength = SCAN_TRAIL_STRENGTH * velocity.abs();
        for col in 0..cols {
            let x = start_x + col as f32 * DOT_STEP;
            let u = (x - band_left) / (band_right - band_left).max(1.0);
            let behind = (sweep - u) * direction;
            let distance = (u - sweep).abs();
            let band = (-(distance * distance) / (2.0 * SCAN_BAND * SCAN_BAND)).exp();
            let trail = if behind > 0.0 {
                (-behind * SCAN_TRAIL).exp() * trail_strength
            } else {
                0.0
            };
            let lit = (band + trail).min(1.0);
            for row in 0..rows {
                let y = start_y + row as f32 * DOT_STEP;
                let dx = ((x - center_x).abs() - straight).max(0.0);
                let edge_distance = mask_r - (dx * dx + (y - center_y).powi(2)).sqrt();
                if edge_distance <= 0.0 {
                    continue;
                }
                let edge = (edge_distance / DOT_EDGE_FADE).min(1.0);
                let radius = ((DOT_BASE_R + (DOT_PEAK_R - DOT_BASE_R) * lit)
                    * (0.6 + 0.4 * edge))
                    .min(edge_distance);
                let opacity = (0.2 + 0.75 * lit) * edge * alpha;
                if opacity < 0.01 || radius < 0.15 {
                    continue;
                }
                let dot_color = if self.look.theme.tone == Tone::Light {
                    paint::accent(&self.look, opacity)
                } else {
                    fg(&self.look, opacity)
                };
                canvas.fill_circle(Point::new(x, y), radius, dot_color);
            }
        }
    }
    /// 悬停提示：回车图标 +「直接输入」。
    fn draw_skip_hint<T: TextEngine<Layout = L>, C: Canvas<Text = T>>(
        &self,
        canvas: &mut C,
        pill: Rect,
        alpha: f32,
    ) {
        const ICON_W: f32 = 9.0;
        const ICON_GAP: f32 = 6.0;
        let color = fg(&self.look, alpha);
        let fallback_layout;
        let (layout, text_w) = if let Some((cached, w)) = self.skip_hint_layout.as_ref() {
            (Some(cached), *w)
        } else {
            fallback_layout = canvas
                .text()
                .layout(self.skip_hint_text(), &text_style(12.0, false), 200.0, 40.0);
            let w = fallback_layout
                .as_ref()
                .map_or(0.0, |l| canvas.text().metrics(l).width);
            (fallback_layout.as_ref(), w)
        };
        let total = ICON_W + ICON_GAP + text_w;
        let left = (pill.left + pill.right - total) / 2.0;
        let cy = (pill.top + pill.bottom) / 2.0;
        let stroke = Stroke::plain(1.4);
        let right = left + ICON_W;
        canvas.line(Point::new(right, cy - 4.0), Point::new(right, cy + 1.5), color, stroke);
        canvas.line(Point::new(right, cy + 1.5), Point::new(left, cy + 1.5), color, stroke);
        canvas.line(Point::new(left, cy + 1.5), Point::new(left + 3.0, cy - 1.5), color, stroke);
        canvas.line(Point::new(left, cy + 1.5), Point::new(left + 3.0, cy + 4.5), color, stroke);
        if let Some(layout) = layout {
            let height = canvas.text().metrics(layout).height;
            canvas.draw_text(
                layout,
                Point::new(left + ICON_W + ICON_GAP, cy - height / 2.0),
                color,
                None,
            );
        }
    }
    /// 通知内容按最终尺寸排好并居中；面板比它小时用面板自身裁掉露在外面的部分。
    fn draw_notice<T: TextEngine<Layout = L>, C: Canvas<Text = T>>(
        &self,
        canvas: &mut C,
        pill: Rect,
        alpha: f32,
    ) {
        let (width, height) = self.notice_size;
        let bottom = Self::content_bottom();
        let rect = Rect::new(
            (LOGICAL_WIDTH - width) / 2.0,
            bottom - height,
            (LOGICAL_WIDTH + width) / 2.0,
            bottom,
        );
        let warn = self.notice_warn;
        // 面板还没长到通知的尺寸（从胶囊展开，或换成更长的一句话）时才需要裁。
        let clipped = pill.width() < width - 0.1 || pill.height() < height - 0.1;
        if clipped {
            canvas.save();
            canvas.clip_rect(pill);
        }
        let color = if warn {
            if self.look.theme.tone == Tone::Light {
                self.look.color(220.0 / 255.0, 38.0 / 255.0, 38.0 / 255.0, alpha)
            } else {
                self.look.color(248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0, alpha)
            }
        } else if self.look.theme.tone == Tone::Light {
            self.look.color(5.0 / 255.0, 150.0 / 255.0, 105.0 / 255.0, alpha)
        } else {
            self.look.color(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, alpha)
        };
        let icon_cx = rect.left + NOTICE_PAD_X + NOTICE_ICON / 2.0;
        let icon_cy = (rect.top + rect.bottom) / 2.0;
        if warn {
            let r = NOTICE_ICON / 2.0 - 1.0;
            let top = Point::new(icon_cx, icon_cy - r);
            let left = Point::new(icon_cx - r, icon_cy + r * 0.8);
            let right = Point::new(icon_cx + r, icon_cy + r * 0.8);
            canvas.line(top, left, color, Stroke::plain(1.8));
            canvas.line(left, right, color, Stroke::plain(1.8));
            canvas.line(right, top, color, Stroke::plain(1.8));
            canvas.line(
                Point::new(icon_cx, icon_cy - r * 0.35),
                Point::new(icon_cx, icon_cy + r * 0.3),
                color,
                Stroke::plain(1.8),
            );
            canvas.fill_circle(Point::new(icon_cx, icon_cy + r * 0.55), 1.2, color);
        } else {
            canvas.stroke_circle(
                Point::new(icon_cx, icon_cy),
                NOTICE_ICON / 2.0 - 1.0,
                color,
                Stroke::plain(1.8),
            );
            let check = [
                (icon_cx - 3.5, icon_cy + 0.5),
                (icon_cx - 0.8, icon_cy + 3.2),
                (icon_cx + 4.0, icon_cy - 3.0),
            ];
            canvas.line(
                Point::new(check[0].0, check[0].1),
                Point::new(check[1].0, check[1].1),
                color,
                Stroke::plain(2.0),
            );
            canvas.line(
                Point::new(check[1].0, check[1].1),
                Point::new(check[2].0, check[2].1),
                color,
                Stroke::plain(2.0),
            );
        }
        let bounds = Rect::new(
            rect.left + NOTICE_PAD_X + NOTICE_ICON + NOTICE_ICON_GAP,
            rect.top,
            rect.right - NOTICE_PAD_X,
            rect.bottom,
        );
        if let Some(layout) = self.notice_layout.as_ref() {
            canvas.draw_text(
                layout,
                Point::new(bounds.left, bounds.top),
                fg(&self.look, alpha),
                None,
            );
        }
        if clipped {
            canvas.restore();
        }
    }
}

/// 通知面板尺寸与最终文字布局：一行放得下时和胶囊同高，宽度贴着文字；放不下时在最大宽度内换行加高。
fn build_notice_layout<T: TextEngine>(
    text: &T,
    content: &str,
) -> ((f32, f32), Option<T::Layout>) {
    let chrome = NOTICE_PAD_X * 2.0 + NOTICE_ICON + NOTICE_ICON_GAP;
    let style = text_style(NOTICE_TEXT_SIZE, true);
    let metrics = text
        .layout(content, &style, NOTICE_MAX_W - chrome, 10_000.0)
        .map(|layout| text.metrics(&layout));
    let (width, height) = metrics.map_or((0.0, 0.0), |metrics| (metrics.width, metrics.height));
    let size = (
        (width + chrome).min(NOTICE_MAX_W),
        (height + NOTICE_PAD_Y * 2.0).max(PILL_H),
    );
    let layout = text.layout(content, &style, (size.0 - chrome).max(1.0), size.1);
    (size, layout)
}

fn utf16_offset(text: &str, char_index: usize) -> u32 {
    text.chars()
        .take(char_index)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

/// 静音底噪的轻微自然起伏（可复现）：组合非公度正弦波与哈希扰动，模拟真实麦克风底噪。
fn ambient_bar_level(seq: u32) -> f32 {
    let t = seq as f32;
    let hash = seq.wrapping_mul(2_654_435_761) >> 24;
    let jitter = hash as f32 / 255.0;
    let wave = 0.5
        + 0.25 * (t * 0.73).sin()
        + 0.15 * (t * 1.61 + 0.8).cos()
        + 0.10 * (jitter * 2.0 - 1.0);
    WAVE_AMBIENT_MIN + wave.clamp(0.0, 1.0) * (WAVE_AMBIENT_MAX - WAVE_AMBIENT_MIN)
}

/// 胶囊柱高：分段 RMS 线性归一后略微压缩，弱音也看得到，正常说话不会顶满。
fn bar_level(rms: f32) -> f32 {
    let normalized = if rms.is_nan() { 0.0 } else { (rms / WAVE_FULL_RMS).clamp(0.0, 1.0) };
    normalized.powf(0.8)
}

fn text_style(size: f32, centered: bool) -> TextStyle<'static> {
    TextStyle {
        family: FontFamily::SystemUi,
        size,
        weight: 400,
        align: TextAlign::Leading,
        paragraph: if centered {
            ParagraphAlign::Center
        } else {
            ParagraphAlign::Near
        },
        wrap: true,
        line_spacing: None,
    }
}

/// 感知响度曲线，移植自 ui/src/floating-orb/interaction.ts 的 floatingOrbWaveScale。
pub fn wave_scale(value: f32) -> f32 {
    // JS 侧 `Number(value) || 0` 会把 NaN 归 0。
    let normalized = if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    };
    (normalized.sqrt() * 1.8).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Color;
    use crate::window::{CursorShape, PointerEvent, PointerModel, PointerStep};
    use crate::testing::{Draw, FakeLayout, FakeText, RecordingCanvas};
    use std::rc::Rc;

    type Model = Indicator<Rc<FakeLayout>>;

    fn cx(now: Instant, text: &FakeText) -> Cx<'_, FakeText> {
        Cx {
            now,
            dpi: 144,
            area: PxRect::new(0, 0, 1920, 1040),
            text,
        }
    }
    fn settled(model: &mut Model, now: Instant, text: &FakeText) {
        model.on_frame(0.016, &cx(now, text));
        model.on_frame(0.320, &cx(now + Duration::from_millis(320), text));
    }
    #[test]
    fn notice_deadline_starts_exit_once_and_hides_after_transition() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Model::new(&Look::WINDOWS_LEGACY);
        assert_eq!(
            model.apply(Command::ShowNotice("通知".into()), &cx(now, &text)),
            vec![WindowOp::Redraw, WindowOp::RaiseTopmost]
        );
        settled(&mut model, now, &text);
        model.on_frame(0.016, &cx(now + Duration::from_millis(3499), &text));
        assert_eq!(model.transition.visual(), 1.0);
        assert_eq!(
            model.on_frame(0.001, &cx(now + Duration::from_millis(3500), &text)),
            vec![WindowOp::Redraw]
        );
        assert!(model.transition.is_animating());
        assert!(<Model as OverlayModel<FakeText>>::is_static_transition(&model));
        assert_eq!(model.notice_deadline, None);
        assert_eq!(
            model.on_frame(0.140, &cx(now + Duration::from_millis(3640), &text)),
            vec![WindowOp::Hide, WindowOp::Redraw]
        );
        assert!(!<Model as OverlayModel<FakeText>>::wants_frames(
            &model, now
        ));
        assert!(model.prepare_frame(&cx(now, &text)).is_none());
    }
    #[test]
    fn prepare_cancels_notice_deadline_but_keeps_visible_notice() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(Command::ShowNotice("保留通知".into()), &cx(now, &text));
        settled(&mut model, now, &text);
        model.apply(Command::Prepare, &cx(now + Duration::from_secs(1), &text));
        model.on_frame(4.0, &cx(now + Duration::from_secs(5), &text));
        assert_eq!(model.state, Some(IndicatorState::Notice));
        assert_eq!(model.notice_text, "保留通知");
        assert_eq!(model.transition.visual(), 1.0);
    }
    #[test]
    fn hidden_hide_is_immediate_and_hide_show_before_first_frame_stays_visible() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        assert_eq!(
            model.apply(Command::Hide, &cx(now, &text)),
            vec![WindowOp::Hide]
        );
        model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        assert!(model.apply(Command::Hide, &cx(now, &text)).is_empty());
        model.apply(
            Command::SetState(IndicatorState::Processing),
            &cx(now, &text),
        );
        model.on_frame(1.0, &cx(now + Duration::from_secs(1), &text));
        assert_eq!(model.state, Some(IndicatorState::Processing));
        assert_eq!(model.transition.visual(), 1.0);
    }
    /// 中间结果把末尾改短一行又长回来时，文字框与滚动位置不动；持续变短才收拢。
    #[test]
    fn text_box_grows_at_once_but_shrinks_only_after_hold() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
        let set = |model: &mut Model, chars: usize, at: Instant| {
            model.apply(
                Command::SetText { text: "字".repeat(chars), fade: false, preview_from: None },
                &cx(at, &text),
            );
        };
        set(&mut model, 20, now);
        settled(&mut model, now, &text);
        let line_h = TEXT_SIZE * 1.5;
        set(&mut model, 140, now + Duration::from_millis(400));
        assert_eq!(model.text_target.scroll, line_h);
        assert_eq!(model.text_target.height, 3.0 * line_h + TEXT_PAD_Y * 2.0);

        set(&mut model, 120, now + Duration::from_millis(450));
        model.on_frame(0.3, &cx(now + Duration::from_millis(750), &text));
        assert_eq!(model.text_target.scroll, line_h);
        set(&mut model, 141, now + Duration::from_millis(800));
        model.on_frame(0.5, &cx(now + Duration::from_millis(1300), &text));
        assert_eq!(model.text_target.scroll, line_h);

        set(&mut model, 120, now + Duration::from_millis(1400));
        model.on_frame(0.5, &cx(now + Duration::from_millis(1900), &text));
        assert_eq!(model.text_target.scroll, line_h);
        model.on_frame(0.2, &cx(now + Duration::from_millis(2100), &text));
        assert_eq!(model.text_target.scroll, 0.0);
    }
    /// 末尾先被改短、再长回来时，原先显示过的字不再淡入，只有真正的新字淡入。
    #[test]
    fn text_shortened_then_regrown_only_fades_never_shown_characters() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
        for value in ["今天天气", "今天天", "今天天气很好"] {
            model.apply(Command::SetText { text: value.into(), fade: false, preview_from: None }, &cx(now, &text));
        }
        assert_eq!(model.fresh_from, 4);
        assert!(model.fresh_started.is_some());
    }
    #[test]
    fn fresh_only_fades_one_to_ten_new_characters_and_tracks_utf16() {
        let now = Instant::now();
        let text = FakeText;
        for (old, new, fade, expected) in [
            ("", "", false, None),
            ("旧", "旧", false, None),
            ("旧", "旧新", false, Some(1)),
            ("旧", "旧一二三四五六七八九十", false, Some(1)),
            ("旧", "旧一二三四五六七八九十一", false, None),
            ("旧", "修订", false, None),
            ("旧", "换新", true, Some(0)),
            ("旧", "一二三四五六七八九十一", true, None),
            ("😀", "😀新增", false, Some(1)),
        ] {
            let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
            model.apply(
                Command::SetText {
                    text: old.into(),
                    fade: false,
                    preview_from: None,
                },
                &cx(now, &text),
            );
            model.apply(
                Command::SetState(IndicatorState::Recording),
                &cx(now, &text),
            );
            model.apply(
                Command::SetText {
                    text: new.into(),
                    fade,
                    preview_from: None,
                },
                &cx(now, &text),
            );
            assert_eq!(
                model.fresh_started.map(|_| model.fresh_from),
                expected,
                "{old:?} → {new:?}"
            );
            if old == "😀" {
                model.on_frame(0.08, &cx(now + Duration::from_millis(80), &text));
                let mut canvas = RecordingCanvas::new(144);
                model.draw(&mut canvas, now + Duration::from_millis(90));
                assert!(canvas.calls.iter().any(|call| matches!(
                    call,
                    Draw::Text(
                        _,
                        _,
                        _,
                        Some(TextTint {
                            utf16_start: 2,
                            utf16_len: 2,
                            ..
                        })
                    )
                )));
            }
        }
    }
    /// 正在说的这一句（预览）用浅色画，定稿后整段恢复正常颜色。
    #[test]
    fn preview_sentence_is_drawn_lighter_until_it_is_committed() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
        let mut tint_after = |preview_from: Option<usize>| {
            model.apply(
                Command::SetText { text: "说完了。还在说😀".into(), fade: false, preview_from },
                &cx(now, &text),
            );
            settled(&mut model, now, &text);
            let mut canvas = RecordingCanvas::new(144);
            model.draw(&mut canvas, now + Duration::from_secs(5));
            canvas.calls.iter().find_map(|call| match call {
                Draw::Text(_, _, _, tint) => Some(*tint),
                _ => None,
            })
        };
        let tint = tint_after(Some(4)).unwrap().unwrap();
        assert_eq!((tint.utf16_start, tint.utf16_len), (4, 5), "预览从第 5 个字起，「还在说」加占两个 UTF-16 单元的表情");
        assert_eq!(tint_after(None), Some(None), "整段定稿后不再换色");
    }

    /// 预览文字使用面板混合实色，常显态在 WindowsLegacy 与 Css 下像素一致且保持高对比度，不被双重预乘压暗。
    #[test]
    fn preview_sentence_keeps_high_contrast_across_tones_and_profiles() {
        let now = Instant::now();
        let text = FakeText;
        for tone in [Tone::Dark, Tone::Light] {
            let legacy = Look {
                theme: crate::look::Theme { tone, ..crate::look::Theme::DEFAULT },
                ..Look::WINDOWS_LEGACY
            };
            let css = Look {
                theme: crate::look::Theme { tone, ..crate::look::Theme::DEFAULT },
                ..Look::MACOS_DEFAULT
            };
            let preview_color = |look: &Look| {
                let mut model = Indicator::new(look);
                model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
                model.apply(
                    Command::SetText { text: "正在说话".into(), fade: false, preview_from: Some(0) },
                    &cx(now, &text),
                );
                for step in 0..30 {
                    model.on_frame(0.05, &cx(now + Duration::from_millis(step * 50), &text));
                }
                let mut canvas = RecordingCanvas::new(144);
                model.draw(&mut canvas, now + Duration::from_secs(5));
                canvas
                    .calls
                    .iter()
                    .find_map(|call| match call {
                        Draw::Text(_, _, base, Some(tint)) => Some((*base, tint.color)),
                        _ => None,
                    })
                    .unwrap()
            };
            let (base_legacy, tint_legacy) = preview_color(&legacy);
            let (_, tint_css) = preview_color(&css);
            assert!((tint_legacy.a - 1.0).abs() < 1e-4, "常显态预览字应为不透明混合色，避免 WindowsLegacy 双重预乘");
            assert_eq!(tint_legacy, tint_css, "WindowsLegacy 与 Css 渲染预览字颜色应一致");
            assert_ne!(tint_legacy, base_legacy, "预览字与已定稿文字仍保留层次区分");
            if tone == Tone::Dark {
                assert!(tint_legacy.r > 0.78 && tint_legacy.g > 0.80 && tint_legacy.b > 0.82);
            } else {
                assert!(tint_legacy.r < 0.25 && tint_legacy.g < 0.28 && tint_legacy.b < 0.34);
            }
        }
    }

    #[test]
    fn legacy_draw_keeps_premultiplied_panel_and_work_area_placement() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Processing),
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        let frame = model.prepare_frame(&cx(now, &text)).unwrap();
        assert_eq!(frame.bounds, PxRect::new(615, 776, 690, 282));
        let mut canvas = RecordingCanvas::new(144);
        model.draw(&mut canvas, now);
        assert!(matches!(canvas.calls[0], Draw::FillRounded(_, PILL_RADIUS, c)
            if c == Look::WINDOWS_LEGACY.color(1.0, 1.0, 1.0, 0.97)));
        assert!(matches!(canvas.calls[1], Draw::StrokeRounded(_, _, _, _)));
        assert!(!matches!(canvas.calls[2], Draw::StrokeRounded(_, _, _, _)));
        assert!(!canvas.calls.iter().any(|call| matches!(call, Draw::Text(..))));
    }

    /// 处理中的点阵铺满胶囊，但任何一个点都不能碰到或越过内缩的胶囊遮罩。
    #[test]
    fn scan_dots_stay_inside_the_inset_pill_mask() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Processing),
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        let pill = model.pill_rect();
        let (cx_, cy) = ((pill.left + pill.right) / 2.0, (pill.top + pill.bottom) / 2.0);
        let mask_r = PILL_H / 2.0 - DOT_MASK_INSET;
        let straight = pill.width() / 2.0 - PILL_H / 2.0;
        for step in 0..12 {
            model.on_frame(0.05, &cx(now + Duration::from_millis(400 + step * 50), &text));
            let mut canvas = RecordingCanvas::new(144);
            model.draw(&mut canvas, now);
            let dots: Vec<_> = canvas
                .calls
                .iter()
                .filter_map(|call| match call {
                    Draw::FillCircle(center, radius, _) => Some((*center, *radius)),
                    _ => None,
                })
                .collect();
            assert!(dots.len() > 100, "点阵应铺满胶囊");
            for (center, radius) in dots {
                let dx = ((center.x - cx_).abs() - straight).max(0.0);
                let distance = (dx * dx + (center.y - cy).powi(2)).sqrt();
                assert!(distance + radius <= mask_r + 1e-3, "点越过了遮罩：{center:?}");
            }
        }
    }

    /// 亮带在两端折返时，相邻两帧的点阵几乎一样，不会因为尾巴换边而闪一下。
    #[test]
    fn scan_turnaround_is_continuous() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Processing),
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        let mut radii = |t: f32| {
            model.scan_t = t;
            let mut canvas = RecordingCanvas::new(144);
            model.draw(&mut canvas, now);
            canvas
                .calls
                .iter()
                .filter_map(|call| match call {
                    Draw::FillCircle(_, radius, _) => Some(*radius),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let turn = std::f32::consts::FRAC_PI_2 / SCAN_SPEED;
        let before = radii(turn - 0.008);
        let after = radii(turn + 0.008);
        assert_eq!(before.len(), after.len());
        let jump = before
            .iter()
            .zip(&after)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(jump < 0.05, "折返时点阵跳变：{jump}");
    }

    #[test]
    fn pill_takes_right_click_to_cancel_and_only_smart_processing_click_skips() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY).clickable();
        let ops = model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        assert!(ops.contains(&WindowOp::SetInteractive(true)));
        settled(&mut model, now, &text);
        model.prepare_frame(&cx(now, &text));

        let pill = model.pill_rect();
        let scale = 144.0 / 96.0;
        let inside = (
            (((pill.left + pill.right) / 2.0) * scale) as i32,
            (((pill.top + pill.bottom) / 2.0) * scale) as i32,
        );
        let mut pointer = UiPointer::<IndicatorAction>::default();
        // 录音中：悬停显示手形光标但不展开胶囊；左键直接结束识别并切入处理中；右键立刻退场并取消。
        let hit = <Model as OverlayModel<FakeText>>::hit(&model);
        assert_eq!(
            pointer.event(PointerEvent::RightUp { client: inside }, &hit),
            vec![PointerStep::Model(UiInput::RightClick(PILL_ID))]
        );
        model.input(UiInput::Hover(Some(PILL_ID)), &cx(now, &text));
        assert_eq!(model.pill_target(), PILL_W_RECORDING);
        let hit = <Model as OverlayModel<FakeText>>::hit(&model);
        assert_eq!(pointer.cursor(&hit), CursorShape::Hand);
        assert_eq!(
            model.input(UiInput::Click(PILL_ID), &cx(now, &text)),
            vec![
                WindowOp::Redraw,
                WindowOp::Action(IndicatorAction::Stop),
            ]
        );
        assert_eq!(model.state, Some(IndicatorState::Processing));
        // 处理中左键与悬停均无反应，右键立刻退场并取消。
        let hit = <Model as OverlayModel<FakeText>>::hit(&model);
        assert_eq!(pointer.cursor(&hit), CursorShape::Arrow);
        assert!(model.input(UiInput::Click(PILL_ID), &cx(now, &text)).is_empty());
        // 点在胶囊外不触发。
        assert!(pointer.event(PointerEvent::RightUp { client: (2, 2) }, &hit).is_empty());
        let cancel_ops = model.input(UiInput::RightClick(PILL_ID), &cx(now, &text));
        assert!(cancel_ops.contains(&WindowOp::SetInteractive(false)));
        assert!(cancel_ops.contains(&WindowOp::Action(IndicatorAction::Cancel)));
        assert!(<Model as OverlayModel<FakeText>>::wants_frames(&model, now));

        let ops = model.apply(
            Command::SetState(IndicatorState::SmartProcessing),
            &cx(now, &text),
        );
        assert!(ops.contains(&WindowOp::SetInteractive(true)));
        settled(&mut model, now, &text);
        model.prepare_frame(&cx(now, &text));
        let hit = <Model as OverlayModel<FakeText>>::hit(&model);
        let steps = pointer.event(
            PointerEvent::Move { client: inside, screen: inside },
            &hit,
        );
        assert!(steps.contains(&PointerStep::Model(UiInput::Hover(Some(PILL_ID)))));
        model.input(UiInput::Hover(Some(PILL_ID)), &cx(now, &text));
        assert_eq!(model.pill_target(), PILL_W_HOVER);
        let hit = <Model as OverlayModel<FakeText>>::hit(&model);
        assert_eq!(pointer.cursor(&hit), CursorShape::Hand);
        pointer.event(PointerEvent::LeftDown { client: inside, screen: inside }, &hit);
        assert!(pointer
            .event(PointerEvent::LeftUp { client: inside }, &hit)
            .contains(&PointerStep::Model(UiInput::Click(PILL_ID))));
        // 点击后立即回到处理中、收起悬停，再把跳过交给应用。
        let ops = model.input(UiInput::Click(PILL_ID), &cx(now, &text));
        assert_eq!(
            ops,
            vec![
                WindowOp::Redraw,
                WindowOp::Action(IndicatorAction::SkipSmartProcessing),
            ]
        );
        assert_eq!(model.state, Some(IndicatorState::Processing));
        assert_eq!(model.pill_target(), PILL_W_PROCESSING);

        // 通知恢复点击穿透。
        let ops = model.apply(Command::SetState(IndicatorState::Fallback), &cx(now, &text));
        assert!(ops.contains(&WindowOp::SetInteractive(false)));

        // 宿主没接通指针（macOS）时始终点击穿透。
        let mut passive = Indicator::new(&Look::WINDOWS_LEGACY);
        let ops = passive.apply(
            Command::SetState(IndicatorState::SmartProcessing),
            &cx(now, &text),
        );
        assert!(!ops.contains(&WindowOp::SetInteractive(true)));
    }

    /// 胶囊与通知是同一块面板：切换时宽度逐帧过渡、两种内容交叉淡化，不是瞬间换成另一块。
    #[test]
    fn switching_between_pill_and_notice_animates_the_same_panel() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::MACOS_DEFAULT);
        model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
        settled(&mut model, now, &text);
        let pill_w = model.pill_rect().width();
        assert_eq!(pill_w, PILL_W_RECORDING);

        let later = now + Duration::from_secs(1);
        model.apply(Command::SetState(IndicatorState::Fallback), &cx(later, &text));
        let target = model.notice_size.0;
        assert!(target > pill_w);
        assert!(<Model as OverlayModel<FakeText>>::wants_frames(&model, later));
        model.on_frame(0.016, &cx(later + Duration::from_millis(16), &text));
        let mid = model.pill_rect().width();
        assert!(mid > pill_w && mid < target, "宽度应在过渡中：{mid}");
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, later);
        // 过渡中通知内容被当时的面板裁住，文字半透明地开始出现。
        let pill = model.pill_rect();
        assert!(canvas
            .calls
            .iter()
            .any(|call| matches!(call, Draw::Clip(rect) if *rect == pill)));
        assert!(canvas.calls.iter().any(|call| matches!(
            call,
            Draw::Text(text, _, color, _) if text == FALLBACK_TEXT && color.a > 0.0 && color.a < 1.0
        )));

        let mut at = later;
        for _ in 0..120 {
            at += Duration::from_millis(16);
            model.on_frame(0.016, &cx(at, &text));
        }
        assert!((model.pill_rect().width() - target).abs() < 0.1);
        // 落定后不再裁剪，静止画面与单独的通知面板一致。
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, at);
        assert!(!canvas.calls.iter().any(|call| matches!(call, Draw::Clip(_))));

        // 换成更长的一句话：面板从旧宽度长过去，期间新内容同样被面板裁住。
        model.apply(
            Command::ShowNotice("没能连接到识别服务，请检查网络后再试一次".into()),
            &cx(at, &text),
        );
        assert!(model.notice_size.0 > target + 20.0);
        model.on_frame(0.016, &cx(at + Duration::from_millis(16), &text));
        let pill = model.pill_rect();
        assert!(pill.width() > target && pill.width() < model.notice_size.0);
        let mut canvas = RecordingCanvas::new(96);
        model.draw(&mut canvas, at);
        assert!(canvas
            .calls
            .iter()
            .any(|call| matches!(call, Draw::Clip(rect) if *rect == pill)));

        // 从隐藏直接弹出通知时不从旧尺寸动画过来。
        let mut fresh = Indicator::new(&Look::MACOS_DEFAULT);
        fresh.apply(Command::ShowNotice("出错了".into()), &cx(now, &text));
        assert!((fresh.pill_rect().width() - fresh.notice_size.0).abs() < 0.001);
    }

    /// 波形按帧连续左移，固定周期出一根柱，周期内的音频块取平均。
    #[test]
    fn waveform_scrolls_continuously_and_averages_chunks_per_bar() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        for rms in [0.05, 0.15] {
            model.apply(
                Command::SetWaveform { level: rms, peaks: vec![rms; 6] },
                &cx(now, &text),
            );
        }
        let prev = model.wave_bars.back().copied().unwrap();
        model.on_frame(0.016, &cx(now + Duration::from_millis(16), &text));
        assert!(model.wave_scroll > 0.05 && model.wave_scroll < 0.15);
        model.on_frame(0.15, &cx(now + Duration::from_millis(166), &text));
        let target = (bar_level(0.05) + bar_level(0.15)) / 2.0;
        let expected = prev * WAVE_NEIGHBOR_SMOOTH + target * (1.0 - WAVE_NEIGHBOR_SMOOTH);
        assert!((model.wave_bars.back().copied().unwrap() - expected).abs() < 1e-5);
        assert!(model.wave_scroll < 0.1);
    }

    /// 静音或未收到音频块时，波形仍保持轻微自然的底噪起伏并持续向前滚动；开口后立刻升高。
    #[test]
    fn waveform_keeps_subtle_ambient_motion_during_silence() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Model::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        // 即使完全没有收到音频块，波形也会带着细微起伏持续前进，而不是死死停住。
        let before = model.wave_bars.clone();
        for step in 1..=10 {
            model.on_frame(0.1, &cx(now + Duration::from_millis(step * 100), &text));
        }
        assert_ne!(model.wave_bars, before);
        assert!(model.wave_scroll < 1.0);
        let min_bar = model.wave_bars.iter().copied().fold(f32::INFINITY, f32::min);
        let max_bar = model.wave_bars.iter().copied().fold(0.0_f32, f32::max);
        assert!(
            min_bar >= WAVE_AMBIENT_MIN * 0.9 && max_bar <= WAVE_AMBIENT_MAX * 1.1,
            "静音底噪应保持在克制范围内：{min_bar}..{max_bar}"
        );
        assert!(
            max_bar - min_bar > 0.005,
            "静音底噪应有轻微高低变化而非完全平直：{min_bar}..{max_bar}"
        );
        model.apply(
            Command::SetWaveform { level: 0.1, peaks: vec![0.1; 6] },
            &cx(now + Duration::from_millis(1000), &text),
        );
        model.on_frame(0.16, &cx(now + Duration::from_millis(1160), &text));
        assert!(model.wave_bars.back().copied().unwrap() > WAVE_AMBIENT_MAX * 2.0);
    }

    #[test]
    fn css_uses_straight_alpha_and_glass_matches_only_visible_panels() {
        use crate::look::{Glass, GlassMaterial};
        let look = Look {
            glass: Some(Glass {
                material: GlassMaterial::UnderWindow,
                tint_percent: 20,
                border_percent: 30,
            }),
            ..Look::MACOS_DEFAULT
        };
        let now = Instant::now();
        let text = FakeText;
        let mut model = Indicator::new(&look);
        let shapes = |model: &Model| <Model as OverlayModel<FakeText>>::glass(model);
        assert!(shapes(&model).is_empty());
        for state in [
            IndicatorState::Recording,
            IndicatorState::Processing,
            IndicatorState::SmartProcessing,
            IndicatorState::Fallback,
            IndicatorState::Notice,
        ] {
            model.apply(Command::SetState(state), &cx(now, &text));
            for value in ["", "这是一段测试文本"] {
                model.apply(
                    Command::SetText {
                        text: value.into(),
                        fade: false,
                        preview_from: None,
                    },
                    &cx(now, &text),
                );
                let mut canvas = RecordingCanvas::new(144);
                model.draw(&mut canvas, now);
                let panels: Vec<_> = canvas
                    .calls
                    .iter()
                    .filter_map(|call| match call {
                        Draw::FillRounded(rect, radius, _)
                            if *radius == PILL_RADIUS || *radius == TEXT_RADIUS =>
                        {
                            Some(Shape::RoundedRect {
                                rect: *rect,
                                radius: *radius,
                            })
                        }
                        _ => None,
                    })
                    .collect();
                let mut glass = shapes(&model);
                // 绘制按文本框→胶囊，遮罩的并集与顺序无关。
                glass.reverse();
                assert_eq!(glass, panels);
            }
        }
        model.apply(
            Command::SetState(IndicatorState::Processing),
            &cx(now, &text),
        );
        model.apply(
            Command::SetText {
                text: String::new(),
                fade: false,
                preview_from: None,
            },
            &cx(now, &text),
        );
        let mut canvas = RecordingCanvas::new(144);
        model.draw(&mut canvas, now);
        assert!(matches!(canvas.calls[0], Draw::FillRounded(_, _, color)
            if color == Color::new(1.0, 1.0, 1.0, 0.97)));
        <Model as OverlayModel<FakeText>>::set_look(&mut model, &Look::MACOS_DEFAULT);
        assert!(shapes(&model).is_empty());
        <Model as OverlayModel<FakeText>>::set_look(
            &mut model,
            &Look {
                glass: look.glass,
                ..Look::WINDOWS_LEGACY
            },
        );
        assert!(shapes(&model).is_empty());
    }

    #[test]
    fn wave_scale_matches_the_perceptual_loudness_curve() {
        assert_eq!(wave_scale(f32::NAN), 0.0);
        assert_eq!(wave_scale(-1.0), 0.0);
        assert_eq!(wave_scale(0.0), 0.0);
        assert_eq!(wave_scale(1.0), 1.0);
        assert_eq!(wave_scale(2.0), 1.0);
        assert!((wave_scale(0.25) - 0.9).abs() < 1e-6);
    }

    #[test]
    fn scrolling_live_text_reuses_cached_layout_across_frames() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Model::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        model.apply(
            Command::SetText {
                text: "这是一段用来填满前两行的实时语音识别内容。".repeat(3),
                fade: false,
                preview_from: None,
            },
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        let t0 = now + Duration::from_millis(340);
        model.apply(
            Command::SetText {
                text: "这是一段持续增长的实时语音识别结果用来测试多行向上滚动的排版缓存。".repeat(8),
                fade: false,
                preview_from: None,
            },
            &cx(t0, &text),
        );
        let initial_ptr = Rc::as_ptr(model.text_layout.as_ref().expect("text layout cached"));
        let mut t = t0;
        for _ in 0..60 {
            t += Duration::from_millis(16);
            model.on_frame(0.016, &cx(t, &text));
            let mut canvas = RecordingCanvas::new(144);
            model.draw(&mut canvas, t);
            assert_eq!(
                Rc::as_ptr(model.text_layout.as_ref().expect("text layout still cached")),
                initial_ptr,
                "60fps 滚动期间不得重建文本排版"
            );
        }
        assert!(model.text_scroll.x > 0.0);
    }

    #[test]
    fn cursor_position_centers_above_pointer_flips_at_top_and_clamps_to_area() {
        let now = Instant::now();
        let text = FakeText;
        let mut model = Model::new(&Look::WINDOWS_LEGACY);
        model.apply(
            Command::SetStyle {
                position: IndicatorPosition::Cursor,
                show_waveform: false,
            },
            &cx(now, &text),
        );
        model.apply(
            Command::SetCursorAnchor(Some(PlacementAnchor::new(960, 600))),
            &cx(now, &text),
        );
        model.apply(
            Command::SetState(IndicatorState::Recording),
            &cx(now, &text),
        );
        model.apply(
            Command::SetText {
                text: "测试鼠标附近预览".into(),
                fade: false,
                preview_from: None,
            },
            &cx(now, &text),
        );
        settled(&mut model, now, &text);
        let scale = 144.0_f32 / 96.0;
        let frame = model.prepare_frame(&cx(now + Duration::from_millis(320), &text)).unwrap();
        let expected_w = (LOGICAL_WIDTH * scale).round() as i32;
        let expected_h = (LOGICAL_HEIGHT * scale).round() as i32;
        assert_eq!(frame.bounds.x, 960 - expected_w / 2);
        let content_bottom_px = frame.bounds.y + expected_h - (WRAP_PADDING_BOTTOM * scale).round() as i32;
        assert_eq!(content_bottom_px, 600 - (CURSOR_GAP_ABOVE * scale).round() as i32);

        // 右下角钳制在工作区内
        model.apply(
            Command::SetCursorAnchor(Some(PlacementAnchor::new(1915, 1035))),
            &cx(now, &text),
        );
        let clamped = model.prepare_frame(&cx(now + Duration::from_millis(320), &text)).unwrap();
        assert_eq!(clamped.bounds.x, 1920 - expected_w);
        assert!(clamped.bounds.bottom() <= 1040);

        // 顶部边缘翻转到指针下方
        let multi_area = Cx {
            now,
            dpi: 96,
            area: PxRect::new(-1920, 0, 1920, 1040),
            text: &text,
        };
        model.apply(
            Command::SetCursorAnchor(Some(PlacementAnchor::new(-1000, 10))),
            &multi_area,
        );
        let flipped = model.prepare_frame(&multi_area).unwrap();
        assert!(flipped.bounds.x >= -1920 && flipped.bounds.right() <= 0);
        assert!(flipped.bounds.y >= 0 && flipped.bounds.bottom() <= 1040);

        model.apply(
            Command::SetCursorAnchor(Some(PlacementAnchor::new(-1000, 150))),
            &multi_area,
        );
        let above = model.prepare_frame(&multi_area).unwrap();
        assert_eq!(
            above.bounds.bottom() - WRAP_PADDING_BOTTOM as i32,
            150 - CURSOR_GAP_ABOVE as i32
        );
    }

    #[test]
    fn hidden_waveform_stops_idle_frames_drops_pill_and_keeps_notices() {
        let now = Instant::now();
        let text = FakeText;
        let step_frames = |model: &mut Model, start: Instant, frames: u32| {
            for i in 1..=frames {
                model.on_frame(0.016, &cx(start + Duration::from_millis(u64::from(i) * 16), &text));
            }
        };
        let mut model = Model::new(&Look::WINDOWS_LEGACY).clickable();
        model.apply(
            Command::SetStyle {
                position: IndicatorPosition::Bottom,
                show_waveform: false,
            },
            &cx(now, &text),
        );
        let ops = model.apply(Command::SetState(IndicatorState::Recording), &cx(now, &text));
        assert!(!ops.contains(&WindowOp::SetInteractive(true)));
        step_frames(&mut model, now, 60);
        assert!(!<Model as OverlayModel<FakeText>>::wants_frames(&model, now + Duration::from_millis(960)));
        assert!(<Model as OverlayModel<FakeText>>::dirty_bounds(&model).is_none());

        let mut empty_canvas = RecordingCanvas::new(144);
        model.draw(&mut empty_canvas, now + Duration::from_millis(960));
        assert!(empty_canvas.calls.is_empty());

        let t_text = now + Duration::from_millis(1000);
        model.apply(
            Command::SetText {
                text: "只看文字预览".into(),
                fade: false,
                preview_from: None,
            },
            &cx(t_text, &text),
        );
        step_frames(&mut model, t_text, 60);
        let t_after_text = t_text + Duration::from_millis(960);
        assert!((model.text_rect().bottom - Indicator::<Rc<FakeLayout>>::content_bottom()).abs() < 0.1);
        assert!(!<Model as OverlayModel<FakeText>>::wants_frames(&model, t_after_text));

        let mut text_canvas = RecordingCanvas::new(144);
        model.draw(&mut text_canvas, t_after_text);
        let rounded_rects = text_canvas
            .calls
            .iter()
            .filter(|call| matches!(call, Draw::FillRounded(..)))
            .count();
        assert_eq!(rounded_rects, 1, "隐藏波形后仅应绘制一个文本框底板");

        // 通知与剪贴板兜底在隐藏波形时仍必须正常渲染
        let t_notice = t_after_text + Duration::from_millis(40);
        model.apply(Command::ShowNotice("出错提示".into()), &cx(t_notice, &text));
        step_frames(&mut model, t_notice, 60);
        assert!(model.shows_pill_surface());
        assert!(<Model as OverlayModel<FakeText>>::dirty_bounds(&model).is_some());
    }

}
