//! 原生输入法候选条跨平台模型：布局、命中测试、亮/暗主题样式、热词/AI 来源微标、
//! 灰字 Tab 续写预览槽位以及多屏混合 DPI 防溢出定位算法。

use std::time::Instant;

use crate::canvas::{Canvas, FontFamily, ParagraphAlign, SvgIcon, TextAlign, TextEngine, TextStyle};
use crate::geom::{Color, Point, PxRect, Rect, Stroke, Transform};
use crate::look::{Look, Tone};
use crate::ui::{paint, HitKind, HitMap, UiInput, UiPointer};
use crate::window::{Cx, FrameSpec, Ops, OverlayModel, WindowEvent, WindowOp};

const CARD_RADIUS: f32 = 8.0;
const ITEM_RADIUS: f32 = 4.0;
/// 严格遵循 DESIGN.md 同心圆角公式：outer 8px = inner 4px + padding 4px。
const CARD_PAD_X: f32 = 4.0;
const CARD_PAD_Y: f32 = 4.0;
const SHADOW_PAD: f32 = 10.0;
const PREEDIT_ROW_H: f32 = 20.0;
const ROW_GAP: f32 = 4.0;
const CAND_ROW_H: f32 = 28.0;
const CAND_GAP: f32 = 4.0;
const CAND_PAD_X: f32 = 7.0;
const MIN_CARD_W: f32 = 160.0;
const PREFERRED_CARD_W: f32 = 680.0;
const MAX_COMMENT_W: f32 = 72.0;
const PAGER_BTN_SIZE: f32 = 20.0;
const PAGER_GAP: f32 = 2.0;
const CARET_GAP_DIP: f32 = 6.0;

const ID_PREV_PAGE: u16 = 1;
const ID_NEXT_PAGE: u16 = 2;
const ID_CANDIDATE_BASE: u16 = 100;

const CHEVRON_LEFT: SvgIcon = SvgIcon {
    key: "ime-cand-prev",
    d: "M15 18l-6-6 6-6",
};
const CHEVRON_RIGHT: SvgIcon = SvgIcon {
    key: "ime-cand-next",
    d: "M9 18l6-6-6-6",
};

/// 候选项来源微标：普通词库 / 屏幕动态热词 / 本地 AI 重排。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CandidateBadge {
    #[default]
    None,
    ScreenHotword,
    AiReranked,
}

/// 单个候选词视图数据。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidateItem {
    pub label: String,
    pub text: String,
    pub comment: String,
    pub badge: CandidateBadge,
}

/// 预留的 AI 辅助渲染槽位（灰字 Tab 续写与纠错状态提示）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AiHintState {
    #[default]
    None,
    CompletionPreview {
        ghost_text: String,
    },
    CorrectionPending,
    CorrectionReady {
        suggestion: String,
    },
}

/// 候选条渲染视图模型。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImeCandidateViewModel {
    pub preedit: String,
    pub cursor: usize,
    pub candidates: Vec<CandidateItem>,
    pub highlighted: usize,
    pub page: usize,
    pub has_prev_page: bool,
    pub has_next_page: bool,
    pub ascii_mode: bool,
    pub ai_hint: AiHintState,
}

impl ImeCandidateViewModel {
    pub fn is_empty(&self) -> bool {
        self.preedit.is_empty()
            && self.candidates.is_empty()
            && self.ai_hint == AiHintState::None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateCommand {
    Show {
        view: ImeCandidateViewModel,
        caret: PxRect,
        work: PxRect,
        monitor_dpi: Option<u32>,
    },
    Update {
        view: ImeCandidateViewModel,
        caret: Option<PxRect>,
        work: Option<PxRect>,
        monitor_dpi: Option<u32>,
    },
    MoveCaret {
        caret: PxRect,
        work: PxRect,
        monitor_dpi: Option<u32>,
    },
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateAction {
    SelectCandidate(usize),
    HoverCandidate(usize),
    PrevPage,
    NextPage,
}

/// 多屏混合 DPI 边界防溢出定位算法（纯函数，物理像素坐标）。
///
/// 规则：
/// 1. 优先放在光标正下方 `caret.bottom() + gap_px`；
/// 2. 下方空间不足时自动翻转至光标上方 `caret.y - gap_px - bar_size.1`；
/// 3. 上下都放不下时优先选余量更大的一侧并夹紧至工作区垂直范围；
/// 4. 水平方向优先与光标左对齐，越界时平滑贴边夹紧进 `[work.x, work.right() - bar_size.0]`；
/// 5. 支持负坐标副屏与任意缩放比例下的 `bar_size`、`gap_px`。
pub fn place_candidate_bar(
    caret: PxRect,
    bar_size: (i32, i32),
    gap_px: i32,
    work: PxRect,
) -> (i32, i32) {
    let w = bar_size.0.max(0);
    let h = bar_size.1.max(0);
    let gap = gap_px.max(0);
    let below_y = caret.bottom() + gap;

    if work.width <= 0 || work.height <= 0 {
        return (caret.x, below_y);
    }

    let max_x = (work.right() - w).max(work.x);
    let x = caret.x.clamp(work.x, max_x);

    let above_y = caret.y - gap - h;
    let y = if below_y + h <= work.bottom() {
        below_y
    } else if above_y >= work.y {
        above_y
    } else {
        let space_below = work.bottom() - caret.bottom();
        let space_above = caret.y - work.y;
        let preferred = if space_above > space_below {
            above_y
        } else {
            below_y
        };
        let max_y = (work.bottom() - h).max(work.y);
        preferred.clamp(work.y, max_y)
    };

    (x, y)
}

struct Palette {
    card: Color,
    border: Color,
    fg: Color,
    muted: Color,
    subtle: Color,
    faint: Color,
    accent_text: Color,
    highlight_fill: Color,
    highlight_border: Color,
    hover_fill: Color,
    badge_hotword_bg: Color,
    badge_hotword_fg: Color,
    badge_ai_bg: Color,
    badge_ai_fg: Color,
    keycap_bg: Color,
    keycap_border: Color,
}

impl Palette {
    fn for_look(look: &Look) -> Self {
        let [ar, ag, ab] = look.theme.accent;
        let (ar, ag, ab) = (
            f32::from(ar) / 255.0,
            f32::from(ag) / 255.0,
            f32::from(ab) / 255.0,
        );
        let accent = Color::new(ar, ag, ab, 1.0);
        let emerald = (16.0 / 255.0, 185.0 / 255.0, 129.0 / 255.0);

        if look.theme.tone == Tone::Light {
            Self {
                card: Color::new(1.0, 1.0, 1.0, 0.99),
                border: Color::new(17.0 / 255.0, 24.0 / 255.0, 39.0 / 255.0, 0.11),
                fg: Color::new(17.0 / 255.0, 24.0 / 255.0, 39.0 / 255.0, 1.0),
                muted: Color::new(71.0 / 255.0, 85.0 / 255.0, 105.0 / 255.0, 1.0),
                subtle: Color::new(92.0 / 255.0, 103.0 / 255.0, 121.0 / 255.0, 1.0),
                faint: Color::new(140.0 / 255.0, 150.0 / 255.0, 166.0 / 255.0, 1.0),
                accent_text: accent,
                highlight_fill: Color::new(ar, ag, ab, 0.10),
                highlight_border: Color::new(ar, ag, ab, 0.24),
                hover_fill: Color::new(17.0 / 255.0, 24.0 / 255.0, 39.0 / 255.0, 0.055),
                badge_hotword_bg: Color::new(emerald.0, emerald.1, emerald.2, 0.12),
                badge_hotword_fg: Color::new(5.0 / 255.0, 150.0 / 255.0, 105.0 / 255.0, 1.0),
                badge_ai_bg: Color::new(ar, ag, ab, 0.12),
                badge_ai_fg: accent,
                keycap_bg: Color::new(17.0 / 255.0, 24.0 / 255.0, 39.0 / 255.0, 0.05),
                keycap_border: Color::new(17.0 / 255.0, 24.0 / 255.0, 39.0 / 255.0, 0.12),
            }
        } else {
            // 暗色调严格遵循 DESIGN.md 纯灰阶（#1F1F1F 浮层，无蓝偏），强调文本由 theme.accent 派生提亮。
            let [atr, atg, atb] = crate::look::Theme::mix_rgb(look.theme.accent, [255, 255, 255], 0.42);
            let [abr, abg, abb] = crate::look::Theme::mix_rgb(look.theme.accent, [255, 255, 255], 0.52);
            Self {
                card: Color::new(31.0 / 255.0, 31.0 / 255.0, 31.0 / 255.0, 0.985),
                border: Color::new(1.0, 1.0, 1.0, 0.10),
                fg: Color::new(240.0 / 255.0, 240.0 / 255.0, 240.0 / 255.0, 1.0),
                muted: Color::new(184.0 / 255.0, 184.0 / 255.0, 184.0 / 255.0, 1.0),
                subtle: Color::new(140.0 / 255.0, 140.0 / 255.0, 140.0 / 255.0, 1.0),
                faint: Color::new(94.0 / 255.0, 94.0 / 255.0, 94.0 / 255.0, 1.0),
                accent_text: Color::new(
                    f32::from(atr) / 255.0,
                    f32::from(atg) / 255.0,
                    f32::from(atb) / 255.0,
                    1.0,
                ),
                highlight_fill: Color::new(ar, ag, ab, 0.18),
                highlight_border: Color::new(ar, ag, ab, 0.36),
                hover_fill: Color::new(1.0, 1.0, 1.0, 0.075),
                badge_hotword_bg: Color::new(emerald.0, emerald.1, emerald.2, 0.18),
                badge_hotword_fg: Color::new(52.0 / 255.0, 211.0 / 255.0, 153.0 / 255.0, 1.0),
                badge_ai_bg: Color::new(ar, ag, ab, 0.22),
                badge_ai_fg: Color::new(
                    f32::from(abr) / 255.0,
                    f32::from(abg) / 255.0,
                    f32::from(abb) / 255.0,
                    1.0,
                ),
                keycap_bg: Color::new(1.0, 1.0, 1.0, 0.07),
                keycap_border: Color::new(1.0, 1.0, 1.0, 0.14),
            }
        }
    }
}

fn text_style(size: f32, weight: u16) -> TextStyle<'static> {
    TextStyle {
        family: FontFamily::SystemUi,
        size,
        weight,
        align: TextAlign::Leading,
        paragraph: ParagraphAlign::Center,
        wrap: false,
        line_spacing: None,
    }
}

fn measure_width<T: TextEngine>(engine: &T, text: &str, style: &TextStyle<'_>, max_w: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    engine
        .layout(text, style, max_w, 40.0)
        .map(|l| engine.metrics(&l).width)
        .unwrap_or(0.0)
}

#[derive(Clone, Copy, Debug)]
struct ItemSlot {
    index: usize,
    rect: Rect,
    label_rect: Rect,
    text_rect: Rect,
    wrap: bool,
    badge_rect: Option<Rect>,
    comment_rect: Option<Rect>,
}

#[derive(Clone, Debug)]
struct Layout {
    card: Rect,
    preedit_rect: Rect,
    caret_x: Option<f32>,
    ghost_rect: Option<Rect>,
    tab_cap_rect: Option<Rect>,
    status_hint_rect: Option<Rect>,
    prev_btn: Option<Rect>,
    next_btn: Option<Rect>,
    items: Vec<ItemSlot>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            card: Rect::new(
                SHADOW_PAD,
                SHADOW_PAD,
                SHADOW_PAD + MIN_CARD_W,
                SHADOW_PAD + CARD_PAD_Y * 2.0 + PREEDIT_ROW_H + ROW_GAP + CAND_ROW_H,
            ),
            preedit_rect: Rect::ZERO,
            caret_x: None,
            ghost_rect: None,
            tab_cap_rect: None,
            status_hint_rect: None,
            prev_btn: None,
            next_btn: None,
            items: Vec::new(),
        }
    }
}

fn badge_label(badge: CandidateBadge, locale: crate::look::Locale) -> Option<&'static str> {
    match badge {
        CandidateBadge::None => None,
        CandidateBadge::ScreenHotword => Some(locale.tr("屏", "螢", "Scr")),
        CandidateBadge::AiReranked => Some("AI"),
    }
}

fn compute_layout<T: TextEngine>(
    view: &ImeCandidateViewModel,
    engine: &T,
    locale: crate::look::Locale,
    work_width: f32,
) -> Layout {
    let preedit_style = text_style(12.5, 500);
    let label_style = text_style(11.5, 500);
    // 按高亮时的最宽字重（600）测量候选词，避免高亮态加粗比 400 宽出 1~2px 触发省略号截断，
    // 且切换高亮时整条候选窗宽度保持稳定不跳动。
    let cand_style = text_style(13.5, 600);
    let comment_style = text_style(11.0, 400);
    let badge_style = text_style(10.0, 600);
    let hint_style = text_style(11.5, 500);

    let show_pager = view.has_prev_page || view.has_next_page;
    let pager_w = if show_pager {
        PAGER_BTN_SIZE * 2.0 + PAGER_GAP + 6.0
    } else {
        0.0
    };

    // 1. 计算第一行（preedit + 可选 AI 提示 / Tab 续写预览 + 翻页按钮）所需宽度
    let preedit_w = measure_width(engine, &view.preedit, &preedit_style, work_width).ceil() + 2.0;
    let mut top_extra_w = 0.0;
    let mut ghost_w = 0.0;
    let mut tab_cap_w = 0.0;
    let mut status_hint_w = 0.0;

    match &view.ai_hint {
        AiHintState::None => {}
        AiHintState::CompletionPreview { ghost_text } if !ghost_text.is_empty() => {
            ghost_w = (measure_width(engine, ghost_text, &hint_style, 200.0).ceil() + 2.0)
                .min(200.0);
            tab_cap_w = measure_width(engine, "Tab", &badge_style, 40.0).ceil() + 10.0;
            top_extra_w = 4.0 + ghost_w + 6.0 + tab_cap_w;
        }
        AiHintState::CompletionPreview { .. } => {}
        AiHintState::CorrectionPending => {
            status_hint_w = measure_width(engine, locale.tr("AI 纠错中…", "AI 校正中…", "AI correcting…"), &hint_style, 120.0).ceil() + 2.0;
            top_extra_w = 10.0 + status_hint_w;
        }
        AiHintState::CorrectionReady { suggestion } if !suggestion.is_empty() => {
            let text = format!("{}{suggestion}", locale.tr("纠错：", "校正：", "Fix: "));
            status_hint_w =
                (measure_width(engine, &text, &hint_style, 200.0).ceil() + 2.0).min(200.0);
            top_extra_w = 10.0 + status_hint_w;
        }
        AiHintState::CorrectionReady { .. } => {}
    }

    let top_row_needed = CARD_PAD_X * 2.0 + preedit_w + top_extra_w + pager_w + 8.0;

    // 2. 测量每个候选项自然宽度
    struct MeasuredItem {
        label_w: f32,
        badge_w: f32,
        comment_w: f32,
        total_w: f32,
    }
    let mut measured = Vec::with_capacity(view.candidates.len());
    for item in &view.candidates {
        let lbl = if item.label.is_empty() {
            "1".to_string()
        } else {
            item.label.clone()
        };
        let label_w = (measure_width(engine, &lbl, &label_style, 24.0).ceil() + 1.0).max(9.0);
        let text_w = (measure_width(engine, &item.text, &cand_style, work_width).ceil() + 3.0)
            .max(14.0);
        let badge_w = badge_label(item.badge, locale)
            .map(|b| measure_width(engine, b, &badge_style, 32.0).ceil() + 10.0)
            .unwrap_or(0.0);
        let comment_w = if item.comment.is_empty() || badge_w > 0.0 {
            0.0
        } else {
            (measure_width(engine, &item.comment, &comment_style, MAX_COMMENT_W).ceil() + 2.0)
                .min(MAX_COMMENT_W)
        };
        let mut total_w = CAND_PAD_X * 2.0 + label_w + 4.0 + text_w;
        if badge_w > 0.0 {
            total_w += 4.0 + badge_w;
        }
        if comment_w > 0.0 {
            total_w += 4.0 + comment_w;
        }
        measured.push(MeasuredItem {
            label_w,
            badge_w,
            comment_w,
            total_w,
        });
    }

    let items_sum_w: f32 = measured.iter().map(|m| m.total_w).sum::<f32>()
        + (measured.len().saturating_sub(1) as f32) * CAND_GAP;
    let cand_row_needed = CARD_PAD_X * 2.0 + items_sum_w;

    // 一般候选在常规宽度内折到下一行。单项更长时允许整条扩展至当前屏幕工作区。
    let longest = measured.iter().map(|m| m.total_w).fold(0.0, f32::max);
    let limit = PREFERRED_CARD_W.max(longest + CARD_PAD_X * 2.0).min(work_width);
    let card_w = top_row_needed.max(cand_row_needed).max(MIN_CARD_W).ceil().min(limit);
    let mut card = Rect::new(
        SHADOW_PAD,
        SHADOW_PAD,
        SHADOW_PAD + card_w,
        SHADOW_PAD + CARD_PAD_Y * 2.0 + PREEDIT_ROW_H,
    );

    // 3. 摆放第一行元素
    let row1_top = card.top + CARD_PAD_Y;
    let row1_bottom = row1_top + PREEDIT_ROW_H;
    let (prev_btn, next_btn, row1_right_limit) = if show_pager {
        let next_left = card.right - CARD_PAD_X - PAGER_BTN_SIZE;
        let prev_left = next_left - PAGER_GAP - PAGER_BTN_SIZE;
        let btn_top = row1_top + (PREEDIT_ROW_H - PAGER_BTN_SIZE) * 0.5;
        (
            Some(Rect::new(
                prev_left,
                btn_top,
                prev_left + PAGER_BTN_SIZE,
                btn_top + PAGER_BTN_SIZE,
            )),
            Some(Rect::new(
                next_left,
                btn_top,
                next_left + PAGER_BTN_SIZE,
                btn_top + PAGER_BTN_SIZE,
            )),
            prev_left - 6.0,
        )
    } else {
        (None, None, card.right - CARD_PAD_X)
    };

    let preedit_left = card.left + CARD_PAD_X + 2.0;
    let preedit_right = (preedit_left + preedit_w)
        .min((row1_right_limit - top_extra_w).max(preedit_left + 32.0))
        .min(row1_right_limit);
    let preedit_rect = Rect::new(preedit_left, row1_top, preedit_right, row1_bottom);

    let caret_x = if !view.preedit.is_empty() {
        let prefix: String = view.preedit.chars().take(view.cursor).collect();
        let offset = measure_width(engine, &prefix, &preedit_style, preedit_rect.width());
        Some((preedit_left + offset).min(preedit_right))
    } else {
        None
    };

    let mut ghost_rect = None;
    let mut tab_cap_rect = None;
    let mut status_hint_rect = None;

    match &view.ai_hint {
        AiHintState::CompletionPreview { ghost_text } if !ghost_text.is_empty() => {
            let g_left = if view.preedit.is_empty() {
                card.left + CARD_PAD_X + 2.0
            } else {
                preedit_rect.right + 4.0
            };
            let avail = row1_right_limit - g_left - tab_cap_w - 6.0;
            if avail > 12.0 {
                let gw = ghost_w.min(avail);
                ghost_rect = Some(Rect::new(g_left, row1_top, g_left + gw, row1_bottom));
                let cap_left = g_left + gw + 6.0;
                tab_cap_rect = Some(Rect::new(
                    cap_left,
                    row1_top + 2.0,
                    (cap_left + tab_cap_w).min(row1_right_limit),
                    row1_bottom - 2.0,
                ));
            }
        }
        AiHintState::CorrectionPending | AiHintState::CorrectionReady { .. }
            if status_hint_w > 0.0 =>
        {
            let h_left = (row1_right_limit - status_hint_w).max(preedit_rect.right + 8.0);
            if row1_right_limit - h_left > 16.0 {
                status_hint_rect = Some(Rect::new(h_left, row1_top, row1_right_limit, row1_bottom));
            }
        }
        _ => {}
    }

    // 候选框同时用作绘制和命中区域，换行不改变页内编号。
    let left = card.left + CARD_PAD_X;
    let inner_right = card.right - CARD_PAD_X;
    let mut x = left;
    let mut y = row1_bottom + ROW_GAP;
    let mut items = Vec::with_capacity(measured.len());

    for (idx, m) in measured.into_iter().enumerate() {
        if x > left && x + m.total_w > inner_right {
            x = left;
            y = card.bottom - CARD_PAD_Y + ROW_GAP;
        }
        let right = (x + m.total_w).min(inner_right);
        let label_left = x + CAND_PAD_X;
        let text_left = label_left + m.label_w + 4.0;
        let suffix = m.badge_w.max(m.comment_w);
        let text_right = right - CAND_PAD_X - if suffix > 0.0 { 4.0 + suffix } else { 0.0 };
        let wrap = m.total_w > inner_right - left || view.candidates[idx].text.contains('\n');
        let height = if wrap {
            let style = TextStyle { wrap: true, ..cand_style };
            engine.layout(&view.candidates[idx].text, &style, text_right - text_left, 65536.0)
                .map(|l| (engine.metrics(&l).height.ceil() + 8.0).max(CAND_ROW_H))
                .unwrap_or(CAND_ROW_H)
        } else {
            CAND_ROW_H
        };
        let bottom = y + height;
        let suffix_left = text_right + 4.0;
        let badge_top = y + (height - CAND_ROW_H) * 0.5 + 6.0;
        items.push(ItemSlot {
            index: idx,
            rect: Rect::new(x, y, right, bottom),
            label_rect: Rect::new(label_left, y, label_left + m.label_w, bottom),
            text_rect: Rect::new(text_left, y, text_right, bottom),
            wrap,
            badge_rect: (m.badge_w > 0.0).then(|| Rect::new(
                suffix_left, badge_top, suffix_left + m.badge_w, badge_top + CAND_ROW_H - 12.0,
            )),
            comment_rect: (m.comment_w > 0.0).then(|| Rect::new(
                suffix_left, y, suffix_left + m.comment_w, bottom,
            )),
        });
        card.bottom = card.bottom.max(bottom + CARD_PAD_Y);
        x = right + CAND_GAP;
    }

    Layout {
        card,
        preedit_rect,
        caret_x,
        ghost_rect,
        tab_cap_rect,
        status_hint_rect,
        prev_btn,
        next_btn,
        items,
    }
}

pub struct ImeCandidate {
    look: Look,
    dpi: u32,
    visible: bool,
    view: ImeCandidateViewModel,
    caret: PxRect,
    work: PxRect,
    layout: Layout,
    hover: Option<u16>,
    pressed: Option<u16>,
    locale_dirty: bool,
}

impl ImeCandidate {
    pub fn new(dpi: u32, look: &Look) -> Self {
        Self {
            look: *look,
            dpi: dpi.max(96),
            visible: false,
            view: ImeCandidateViewModel::default(),
            caret: PxRect::default(),
            work: PxRect::default(),
            layout: Layout::default(),
            hover: None,
            pressed: None,
            locale_dirty: false,
        }
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    /// 计算包含透明阴影边衬的物理窗口矩形；可见卡片自身严格按 `place_candidate_bar` 定位。
    pub fn bounds(&self) -> PxRect {
        let scale = self.scale();
        let card_w_px = (self.layout.card.width() * scale).round() as i32;
        let card_h_px = (self.layout.card.height() * scale).round() as i32;
        let shadow_px = (SHADOW_PAD * scale).round() as i32;
        let gap_px = (CARET_GAP_DIP * scale).round() as i32;
        let (card_x, card_y) = place_candidate_bar(self.caret, (card_w_px, card_h_px), gap_px, self.work);
        PxRect::new(
            card_x - shadow_px,
            card_y - shadow_px,
            card_w_px + shadow_px * 2,
            card_h_px + shadow_px * 2,
        )
    }

    fn relayout<T: TextEngine>(&mut self, engine: &T) {
        let width = if self.work.width > 0 {
            (self.work.width as f32 / self.scale()).floor()
        } else {
            PREFERRED_CARD_W
        };
        self.layout = compute_layout(&self.view, engine, self.look.locale, width);
    }

    fn draw_chevron<C: Canvas>(canvas: &mut C, icon: &SvgIcon, rect: Rect, color: Color) {
        let icon_dip = 12.0;
        let cx = (rect.left + rect.right) * 0.5;
        let cy = (rect.top + rect.bottom) * 0.5;
        canvas.save();
        canvas.concat_transform(Transform {
            scale: icon_dip / 24.0,
            dx: cx - icon_dip * 0.5,
            dy: cy - icon_dip * 0.5,
        });
        canvas.stroke_icon(icon, color, Stroke::round(2.0));
        canvas.restore();
    }
}

impl<T: TextEngine> OverlayModel<T> for ImeCandidate {
    type Command = CandidateCommand;
    type Action = CandidateAction;
    type Pointer = UiPointer<CandidateAction>;

    fn apply(&mut self, command: CandidateCommand, cx: &Cx<'_, T>) -> Ops<CandidateAction> {
        let old_dpi = self.dpi;
        if cx.dpi != 0 {
            self.dpi = cx.dpi;
        }
        match command {
            CandidateCommand::Show {
                view,
                caret,
                work,
                monitor_dpi,
            } => {
                if let Some(d) = monitor_dpi.filter(|&d| d > 0) {
                    self.dpi = d;
                }
                if view.is_empty() {
                    self.visible = false;
                    self.hover = None;
                    self.pressed = None;
                    return vec![WindowOp::Hide];
                }
                self.view = view;
                self.caret = caret;
                self.work = work;
                self.hover = None;
                self.pressed = None;
                self.relayout(cx.text);
                self.visible = true;
                vec![
                    WindowOp::SetBounds(self.bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ]
            }
            CandidateCommand::Update {
                view,
                caret,
                work,
                monitor_dpi,
            } => {
                if let Some(d) = monitor_dpi.filter(|&d| d > 0) {
                    self.dpi = d;
                }
                if view.is_empty() {
                    self.visible = false;
                    self.hover = None;
                    self.pressed = None;
                    return vec![WindowOp::Hide];
                }
                if let Some(c) = caret {
                    self.caret = c;
                }
                if let Some(w) = work {
                    self.work = w;
                }
                self.view = view;
                self.pressed = None;
                self.relayout(cx.text);
                if let Some(id) = self.hover {
                    let valid = (id == ID_PREV_PAGE && self.view.has_prev_page)
                        || (id == ID_NEXT_PAGE && self.view.has_next_page)
                        || (id >= ID_CANDIDATE_BASE
                            && ((id - ID_CANDIDATE_BASE) as usize) < self.layout.items.len());
                    if !valid {
                        self.hover = None;
                    }
                }
                self.visible = true;
                vec![
                    WindowOp::SetBounds(self.bounds()),
                    WindowOp::SetInteractive(true),
                    WindowOp::Redraw,
                    WindowOp::RaiseTopmost,
                ]
            }
            CandidateCommand::MoveCaret {
                caret,
                work,
                monitor_dpi,
            } => {
                if let Some(d) = monitor_dpi.filter(|&d| d > 0) {
                    self.dpi = d;
                }
                self.caret = caret;
                let resize = self.work.width != work.width || old_dpi != self.dpi;
                self.work = work;
                if self.visible {
                    if resize {
                        self.relayout(cx.text);
                    }
                    vec![WindowOp::SetBounds(self.bounds()), WindowOp::Redraw]
                } else {
                    Vec::new()
                }
            }
            CandidateCommand::Hide => {
                self.visible = false;
                self.hover = None;
                self.pressed = None;
                vec![WindowOp::SetInteractive(false), WindowOp::Hide]
            }
        }
    }

    fn input(&mut self, input: UiInput, _: &Cx<'_, T>) -> Ops<CandidateAction> {
        let mut ops = Vec::new();
        match input {
            UiInput::Hover(id) => {
                if self.hover != id {
                    self.hover = id;
                    if let Some(raw) = id {
                        if raw >= ID_CANDIDATE_BASE {
                            ops.push(WindowOp::Action(CandidateAction::HoverCandidate(
                                (raw - ID_CANDIDATE_BASE) as usize,
                            )));
                        }
                    }
                    ops.push(WindowOp::Redraw);
                }
            }
            UiInput::Press(id) => {
                self.pressed = id;
                ops.push(WindowOp::Redraw);
            }
            UiInput::Click(id) => {
                self.pressed = None;
                if id == ID_PREV_PAGE && self.view.has_prev_page {
                    ops.push(WindowOp::Action(CandidateAction::PrevPage));
                } else if id == ID_NEXT_PAGE && self.view.has_next_page {
                    ops.push(WindowOp::Action(CandidateAction::NextPage));
                } else if id >= ID_CANDIDATE_BASE {
                    let idx = (id - ID_CANDIDATE_BASE) as usize;
                    if idx < self.view.candidates.len() {
                        ops.push(WindowOp::Action(CandidateAction::SelectCandidate(idx)));
                    }
                }
                ops.push(WindowOp::Redraw);
            }
            UiInput::RightClick(_)
            | UiInput::PointPress { .. }
            | UiInput::PointDrag { .. }
            | UiInput::PointRelease { .. }
            | UiInput::PointCancel { .. } => {}
        }
        ops
    }

    fn wheel(&mut self, _point: Point, lines: f32, _: &Cx<'_, T>) -> Ops<CandidateAction> {
        if lines > 0.0 && self.view.has_prev_page {
            vec![WindowOp::Action(CandidateAction::PrevPage)]
        } else if lines < 0.0 && self.view.has_next_page {
            vec![WindowOp::Action(CandidateAction::NextPage)]
        } else {
            Vec::new()
        }
    }

    fn window_event(&mut self, event: WindowEvent, cx: &Cx<'_, T>) -> Ops<CandidateAction> {
        if let WindowEvent::DpiChanged { dpi, .. } = event {
            if dpi != 0 && dpi != self.dpi {
                self.dpi = dpi;
                self.relayout(cx.text);
                if self.visible {
                    return vec![WindowOp::SetBounds(self.bounds()), WindowOp::Redraw];
                }
            }
        }
        Vec::new()
    }

    fn set_look(&mut self, look: &Look) -> Ops<CandidateAction> {
        if self.look.locale != look.locale {
            self.locale_dirty = true;
        }
        self.look = *look;
        if self.visible {
            vec![WindowOp::Redraw]
        } else {
            Vec::new()
        }
    }

    fn on_frame(&mut self, _dt: f32, _cx: &Cx<'_, T>) -> Ops<CandidateAction> {
        Vec::new()
    }

    fn wants_frames(&self, _now: Instant) -> bool {
        false
    }

    fn prepare_frame(&mut self, cx: &Cx<'_, T>) -> Option<FrameSpec> {
        if !self.visible {
            return None;
        }
        if cx.dpi != 0 && self.dpi == 0 {
            self.dpi = cx.dpi;
        }
        if self.locale_dirty {
            self.locale_dirty = false;
            self.relayout(cx.text);
        }
        Some(FrameSpec {
            bounds: self.bounds(),
            dpi: self.dpi,
            alpha: 1.0,
        })
    }

    fn hit(&self) -> HitMap {
        let mut map = HitMap::new(self.dpi);
        map.set_hover(self.hover);
        if !self.visible {
            return map;
        }
        for slot in &self.layout.items {
            map.push(
                ID_CANDIDATE_BASE + slot.index as u16,
                slot.rect,
                HitKind::Button,
            );
        }
        if let Some(prev) = self.layout.prev_btn {
            if self.view.has_prev_page {
                map.push(ID_PREV_PAGE, prev, HitKind::Button);
            }
        }
        if let Some(next) = self.layout.next_btn {
            if self.view.has_next_page {
                map.push(ID_NEXT_PAGE, next, HitKind::Button);
            }
        }
        map
    }

    fn draw<C: Canvas<Text = T>>(&self, canvas: &mut C, _now: Instant) {
        if !self.visible {
            return;
        }
        let palette = Palette::for_look(&self.look);
        let light = self.look.theme.tone == Tone::Light;
        let card = self.layout.card;

        // 1. 轻柔悬浮阴影 + 卡片底 + 1px 极细外描边（严格遵循 DESIGN.md 同心圆角 8px/4px）
        paint::soft_rounded_shadow(canvas, card, CARD_RADIUS, light, 0.85, 0.0);
        canvas.fill_rounded_rect(card, CARD_RADIUS, palette.card);
        canvas.stroke_rounded_rect(
            Rect::new(
                card.left + 0.5,
                card.top + 0.5,
                card.right - 0.5,
                card.bottom - 0.5,
            ),
            CARD_RADIUS - 0.5,
            palette.border,
            Stroke::plain(1.0),
        );

        // 2. 第一行：组合拼音串 + 细光标线 + 可选 Tab 续写灰字/纠错提示 + 翻页箭头
        if !self.view.preedit.is_empty() {
            paint::label(
                canvas,
                &self.view.preedit,
                &text_style(12.5, 500),
                self.layout.preedit_rect,
                palette.fg,
            );
        }
        if let Some(cx) = self.layout.caret_x {
            let top = self.layout.preedit_rect.top + 3.0;
            let bottom = self.layout.preedit_rect.bottom - 3.0;
            canvas.line(
                Point::new(cx + 0.5, top),
                Point::new(cx + 0.5, bottom),
                palette.accent_text,
                Stroke::plain(1.25),
            );
        }

        match &self.view.ai_hint {
            AiHintState::CompletionPreview { ghost_text } => {
                if let Some(g_rect) = self.layout.ghost_rect {
                    paint::label(
                        canvas,
                        ghost_text,
                        &text_style(11.5, 400),
                        g_rect,
                        palette.faint,
                    );
                }
                if let Some(cap) = self.layout.tab_cap_rect {
                    canvas.fill_rounded_rect(cap, ITEM_RADIUS, palette.keycap_bg);
                    canvas.stroke_rounded_rect(
                        Rect::new(
                            cap.left + 0.5,
                            cap.top + 0.5,
                            cap.right - 0.5,
                            cap.bottom - 0.5,
                        ),
                        ITEM_RADIUS - 0.5,
                        palette.keycap_border,
                        Stroke::plain(1.0),
                    );
                    let tab_style = TextStyle {
                        family: FontFamily::SystemUi,
                        size: 10.0,
                        weight: 600,
                        align: TextAlign::Center,
                        paragraph: ParagraphAlign::Center,
                        wrap: false,
                        line_spacing: None,
                    };
                    paint::label(canvas, "Tab", &tab_style, cap, palette.subtle);
                }
            }
            AiHintState::CorrectionPending => {
                if let Some(h_rect) = self.layout.status_hint_rect {
                    paint::label(
                        canvas,
                        self.look.locale.tr("AI 纠错中…", "AI 校正中…", "AI correcting…"),
                        &text_style(11.5, 400),
                        h_rect,
                        palette.subtle,
                    );
                }
            }
            AiHintState::CorrectionReady { suggestion } => {
                if let Some(h_rect) = self.layout.status_hint_rect {
                    let msg = format!("{}{suggestion}", self.look.locale.tr("纠错：", "校正：", "Fix: "));
                    paint::label(
                        canvas,
                        &msg,
                        &text_style(11.5, 500),
                        h_rect,
                        palette.accent_text,
                    );
                }
            }
            AiHintState::None => {}
        }

        if let Some(prev) = self.layout.prev_btn {
            if self.view.has_prev_page && self.hover == Some(ID_PREV_PAGE) {
                canvas.fill_rounded_rect(prev, ITEM_RADIUS, palette.hover_fill);
            }
            let col = if self.view.has_prev_page {
                if self.hover == Some(ID_PREV_PAGE) {
                    palette.fg
                } else {
                    palette.muted
                }
            } else {
                palette.faint
            };
            Self::draw_chevron(canvas, &CHEVRON_LEFT, prev, col);
        }
        if let Some(next) = self.layout.next_btn {
            if self.view.has_next_page && self.hover == Some(ID_NEXT_PAGE) {
                canvas.fill_rounded_rect(next, ITEM_RADIUS, palette.hover_fill);
            }
            let col = if self.view.has_next_page {
                if self.hover == Some(ID_NEXT_PAGE) {
                    palette.fg
                } else {
                    palette.muted
                }
            } else {
                palette.faint
            };
            Self::draw_chevron(canvas, &CHEVRON_RIGHT, next, col);
        }

        // 3. 第二行：横向候选项（柔和选中底 + 无左侧竖条 + 屏幕热词/AI 来源微标）
        for slot in &self.layout.items {
            let Some(item) = self.view.candidates.get(slot.index) else {
                continue;
            };
            let id = ID_CANDIDATE_BASE + slot.index as u16;
            let is_highlighted = slot.index == self.view.highlighted;
            let is_hovered = self.hover == Some(id);

            if is_highlighted {
                canvas.fill_rounded_rect(slot.rect, ITEM_RADIUS, palette.highlight_fill);
                canvas.stroke_rounded_rect(
                    Rect::new(
                        slot.rect.left + 0.5,
                        slot.rect.top + 0.5,
                        slot.rect.right - 0.5,
                        slot.rect.bottom - 0.5,
                    ),
                    ITEM_RADIUS - 0.5,
                    palette.highlight_border,
                    Stroke::plain(1.0),
                );
            } else if is_hovered {
                canvas.fill_rounded_rect(slot.rect, ITEM_RADIUS, palette.hover_fill);
            }

            let lbl = if item.label.is_empty() {
                (slot.index + 1).to_string()
            } else {
                item.label.clone()
            };
            paint::label(
                canvas,
                &lbl,
                &text_style(11.5, 500),
                slot.label_rect,
                if is_highlighted {
                    palette.accent_text
                } else {
                    palette.subtle
                },
            );

            paint::label(
                canvas,
                &item.text,
                &TextStyle {
                    wrap: slot.wrap,
                    ..text_style(13.5, if is_highlighted { 600 } else { 400 })
                },
                slot.text_rect,
                if is_highlighted {
                    palette.accent_text
                } else {
                    palette.fg
                },
            );

            if let (Some(b_rect), Some(b_text)) = (slot.badge_rect, badge_label(item.badge, self.look.locale)) {
                let (bg, fg) = match item.badge {
                    CandidateBadge::ScreenHotword => {
                        (palette.badge_hotword_bg, palette.badge_hotword_fg)
                    }
                    CandidateBadge::AiReranked => (palette.badge_ai_bg, palette.badge_ai_fg),
                    CandidateBadge::None => continue,
                };
                canvas.fill_rounded_rect(b_rect, ITEM_RADIUS, bg);
                let b_style = TextStyle {
                    family: FontFamily::SystemUi,
                    size: 10.0,
                    weight: 600,
                    align: TextAlign::Center,
                    paragraph: ParagraphAlign::Center,
                    wrap: false,
                    line_spacing: None,
                };
                paint::label(canvas, b_text, &b_style, b_rect, fg);
            } else if let Some(c_rect) = slot.comment_rect {
                paint::label(
                    canvas,
                    &item.comment,
                    &text_style(11.0, 400),
                    c_rect,
                    palette.faint,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeText, RecordingCanvas};

    fn sample_view() -> ImeCandidateViewModel {
        ImeCandidateViewModel {
            preedit: "shuo'ba".into(),
            cursor: 7,
            candidates: vec![
                CandidateItem {
                    label: "1".into(),
                    text: "说吧".into(),
                    comment: String::new(),
                    badge: CandidateBadge::ScreenHotword,
                },
                CandidateItem {
                    label: "2".into(),
                    text: "说话".into(),
                    comment: String::new(),
                    badge: CandidateBadge::AiReranked,
                },
                CandidateItem {
                    label: "3".into(),
                    text: "硕霸".into(),
                    comment: String::new(),
                    badge: CandidateBadge::None,
                },
            ],
            highlighted: 0,
            page: 0,
            has_prev_page: false,
            has_next_page: true,
            ascii_mode: false,
            ai_hint: AiHintState::CompletionPreview {
                ghost_text: "输入法真好用".into(),
            },
        }
    }

    #[test]
    fn placement_prefers_below_and_flips_above_at_bottom_edge() {
        let work = PxRect::new(0, 0, 1920, 1040);
        // 正常区域：落在光标正下方
        let caret_mid = PxRect::new(300, 400, 2, 24);
        assert_eq!(place_candidate_bar(caret_mid, (320, 64), 6, work), (300, 430));

        // 贴底边：自动翻转到光标上方
        let caret_bottom = PxRect::new(300, 1000, 2, 24);
        assert_eq!(
            place_candidate_bar(caret_bottom, (320, 64), 6, work),
            (300, 1000 - 6 - 64)
        );
    }

    #[test]
    fn placement_clamps_right_edge_and_supports_negative_secondary_monitor() {
        // 右侧越界时贴右边夹紧
        let work = PxRect::new(0, 0, 1920, 1040);
        let caret_right = PxRect::new(1800, 200, 2, 24);
        let (x, y) = place_candidate_bar(caret_right, (360, 64), 6, work);
        assert_eq!(x, 1920 - 360);
        assert_eq!(y, 230);

        // 左侧负坐标副屏（例如 150% DPI 2560x1440 位于主屏左侧）
        let left_monitor = PxRect::new(-2560, 0, 2560, 1400);
        let caret_neg_right = PxRect::new(-120, 1360, 2, 32);
        let (nx, ny) = place_candidate_bar(caret_neg_right, (480, 96), 9, left_monitor);
        assert_eq!(nx, -480);
        assert_eq!(ny, 1360 - 9 - 96);

        // 副屏最左边界防溢出
        let caret_neg_left = PxRect::new(-2580, 50, 2, 24);
        let (lx, ly) = place_candidate_bar(caret_neg_left, (300, 64), 6, left_monitor);
        assert_eq!(lx, -2560);
        assert_eq!(ly, 80);
    }

    #[test]
    fn hit_test_and_click_emit_candidate_and_pager_actions() {
        let mut model = ImeCandidate::new(96, &Look::WINDOWS_LEGACY);
        let text = FakeText;
        let cx = Cx {
            now: Instant::now(),
            dpi: 96,
            area: PxRect::new(0, 0, 1920, 1040),
            text: &text,
        };
        let ops = model.apply(
            CandidateCommand::Show {
                view: sample_view(),
                caret: PxRect::new(200, 200, 2, 20),
                work: PxRect::new(0, 0, 1920, 1040),
                monitor_dpi: Some(144),
            },
            &cx,
        );
        assert!(ops.iter().any(|op| matches!(op, WindowOp::SetBounds(_))));
        assert!(ops.iter().any(|op| matches!(op, WindowOp::Redraw)));

        let hit = <ImeCandidate as OverlayModel<FakeText>>::hit(&model);
        let second = model.layout.items[1].rect;
        let scale = 144.0 / 96.0;
        let client_pt = (
            (((second.left + second.right) * 0.5) * scale).round() as i32,
            (((second.top + second.bottom) * 0.5) * scale).round() as i32,
        );
        let hit_id = hit.at(client_pt).map(|e| e.id);
        assert_eq!(hit_id, Some(ID_CANDIDATE_BASE + 1));

        let click_ops = model.input(UiInput::Click(ID_CANDIDATE_BASE + 1), &cx);
        assert!(click_ops
            .iter()
            .any(|op| matches!(op, WindowOp::Action(CandidateAction::SelectCandidate(1)))));

        let next_ops = model.input(UiInput::Click(ID_NEXT_PAGE), &cx);
        assert!(next_ops
            .iter()
            .any(|op| matches!(op, WindowOp::Action(CandidateAction::NextPage))));

        // 上一页不可用时不触发翻页动作。
        let prev_ops = model.input(UiInput::Click(ID_PREV_PAGE), &cx);
        assert!(!prev_ops
            .iter()
            .any(|op| matches!(op, WindowOp::Action(CandidateAction::PrevPage))));
    }

    #[test]
    fn draw_renders_light_and_dark_themes_with_badges_and_ghost_preview() {
        for tone in [Tone::Light, Tone::Dark] {
            let look = Look {
                theme: crate::look::Theme {
                    tone,
                    ..crate::look::Theme::DEFAULT
                },
                ..Look::WINDOWS_LEGACY
            };
            let mut model = ImeCandidate::new(144, &look);
            let text = FakeText;
            let cx = Cx {
                now: Instant::now(),
                dpi: 144,
                area: PxRect::new(0, 0, 1920, 1040),
                text: &text,
            };
            model.apply(
                CandidateCommand::Show {
                    view: sample_view(),
                    caret: PxRect::new(400, 300, 2, 24),
                    work: PxRect::new(0, 0, 1920, 1040),
                    monitor_dpi: Some(144),
                },
                &cx,
            );
            let mut canvas = RecordingCanvas::new(144);
            model.draw(&mut canvas, Instant::now());
            assert!(
                !canvas.calls.is_empty(),
                "{tone:?} 候选条应产出绘制指令"
            );
        }
    }

    #[test]
    fn update_clears_pressed_and_out_of_bounds_hover_and_derives_dark_accent() {
        let custom_dark = Look {
            theme: crate::look::Theme {
                tone: Tone::Dark,
                accent: [220, 60, 40],
                custom_background: None,
            },
            ..Look::WINDOWS_LEGACY
        };
        let palette = Palette::for_look(&custom_dark);
        // 暗色高亮文字应随自定义暖红强调色派生，而非硬编码浅蓝。
        assert!(palette.accent_text.r > palette.accent_text.b);
        assert!(palette.badge_ai_fg.r > palette.badge_ai_fg.b);

        let mut model = ImeCandidate::new(96, &custom_dark);
        let text = FakeText;
        let cx = Cx {
            now: Instant::now(),
            dpi: 96,
            area: PxRect::new(0, 0, 1920, 1040),
            text: &text,
        };
        model.apply(
            CandidateCommand::Show {
                view: sample_view(),
                caret: PxRect::new(200, 200, 2, 20),
                work: PxRect::new(0, 0, 1920, 1040),
                monitor_dpi: Some(96),
            },
            &cx,
        );
        model.input(UiInput::Hover(Some(ID_CANDIDATE_BASE + 2)), &cx);
        model.input(UiInput::Press(Some(ID_CANDIDATE_BASE + 2)), &cx);
        assert_eq!(model.hover, Some(ID_CANDIDATE_BASE + 2));
        assert_eq!(model.pressed, Some(ID_CANDIDATE_BASE + 2));

        // 更新为仅剩 1 条候选词时，pressed 必须清空，越界的 hover(index=2) 也必须清除。
        let mut shrunk = sample_view();
        shrunk.candidates.truncate(1);
        model.apply(
            CandidateCommand::Update {
                view: shrunk,
                caret: None,
                work: None,
                monitor_dpi: None,
            },
            &cx,
        );
        assert_eq!(model.pressed, None);
        assert_eq!(model.hover, None);
    }

    #[test]
    fn long_candidates_expand_then_wrap_on_narrow_high_dpi_monitors() {
        let mut view = sample_view();
        view.candidates[0].text = "示例长句".repeat(24);
        let text = FakeText;
        let area = PxRect::new(0, 0, 1920, 1040);
        let caret = PxRect::new(400, 200, 2, 20);
        let cx = Cx { now: Instant::now(), dpi: 96, area, text: &text };
        let mut model = ImeCandidate::new(96, &Look::WINDOWS_LEGACY);
        model.apply(CandidateCommand::Show { view, caret, work: area, monitor_dpi: Some(96) }, &cx);
        let first = model.layout.items[0];
        assert!(first.text_rect.width() > PREFERRED_CARD_W && !first.wrap);
        assert!(model.layout.items[1].rect.top > first.rect.bottom);
        let work = PxRect::new(0, 0, 720, 900);
        model.apply(CandidateCommand::MoveCaret { caret, work, monitor_dpi: Some(144) }, &cx);
        assert_eq!(model.layout.items.len(), 3);
        let first = model.layout.items[0];
        assert!(first.wrap && first.rect.height() > CAND_ROW_H);
        assert!(model.layout.card.width() * model.scale() <= work.width as f32);
        assert!(model.layout.items[1].rect.top > first.rect.bottom);
        let mut canvas = RecordingCanvas::new(144);
        model.draw(&mut canvas, Instant::now());
        assert!(canvas.calls.iter().any(|call| matches!(call,
            crate::testing::Draw::Text(text, ..) if text == &model.view.candidates[0].text)));
    }

    #[test]
    fn highlighted_short_item_with_badge_keeps_enough_width_for_bold_text() {
        // 模拟 600 字重比 400 字重宽 15% 的真实字体差异，确保高亮短词带微标不会触发省略号。
        struct BoldWiderText;
        impl TextEngine for BoldWiderText {
            type Layout = f32;
            fn layout(
                &self,
                text: &str,
                style: &TextStyle<'_>,
                _max_width: f32,
                _max_height: f32,
            ) -> Option<f32> {
                let factor = if style.weight >= 600 { 0.72 } else { 0.6 };
                Some(text.chars().count() as f32 * style.size * factor)
            }
            fn metrics(&self, layout: &f32) -> crate::canvas::TextMetrics {
                crate::canvas::TextMetrics {
                    left: 0.0,
                    top: 0.0,
                    width: *layout,
                    height: 16.0,
                    line_count: 1,
                }
            }
            fn layout_rich(
                &self,
                text: &str,
                style: &TextStyle<'_>,
                _runs: &[crate::canvas::TextRun],
                max_width: f32,
                max_height: f32,
            ) -> Option<f32> {
                self.layout(text, style, max_width, max_height)
            }
        }

        let engine = BoldWiderText;
        let view = ImeCandidateViewModel {
            preedit: "vs".into(),
            cursor: 2,
            candidates: vec![
                CandidateItem {
                    label: "1".into(),
                    text: "VS".into(),
                    comment: String::new(),
                    badge: CandidateBadge::ScreenHotword,
                },
                CandidateItem {
                    label: "2".into(),
                    text: "Vs.".into(),
                    comment: String::new(),
                    badge: CandidateBadge::None,
                },
            ],
            highlighted: 0,
            ..Default::default()
        };
        let layout = compute_layout(&view, &engine, crate::look::Locale::ZhHans, 1920.0);
        let bold_w = measure_width(&engine, "VS", &text_style(13.5, 600), PREFERRED_CARD_W);
        assert!(
            layout.items[0].text_rect.width() >= bold_w + 1.0,
            "高亮候选宽度 {} 应大于 600 字重宽度 {}",
            layout.items[0].text_rect.width(),
            bold_w
        );
        assert!(layout.items[0].badge_rect.is_some());
    }
}
