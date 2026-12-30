use std::collections::VecDeque;

use crate::ocr::OcrTextBlock;

pub(super) fn meaningful_chars(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// 光标停在半径这么多像素内才算停留。
const DWELL_RADIUS: i32 = 24;
/// 停留这么久算指着。
const DWELL_MS: u64 = 450;
/// 离上一次指着的位置（或开始说话时的位置）这么远才算新的指向：一直放着不动的鼠标不算。
const MOVE_MIN: i32 = 48;
/// 判断绕圈看最近这段时间的轨迹。
const CIRCLE_WINDOW_MS: u64 = 1_500;
/// 轨迹总长至少是外框对角线的这么多倍、外框又不大时，算绕着某处画圈。
const CIRCLE_PATH_RATIO: f64 = 3.0;
const CIRCLE_MAX_DIAGONAL: f64 = 240.0;
const CIRCLE_MIN_PATH: f64 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerGesture {
    Dwell,
    Circle,
}

/// 从光标轨迹里认出「指着某处」：移到新位置后停住，或绕着一处画圈。
pub(crate) struct PointerTracker {
    anchor: (i32, i32),
    dwell: Option<(u64, i32, i32)>,
    dwell_reported: bool,
    trail: VecDeque<(u64, i32, i32)>,
}

impl PointerTracker {
    pub(crate) fn new(start: (i32, i32)) -> Self {
        Self { anchor: start, dwell: None, dwell_reported: false, trail: VecDeque::new() }
    }

    /// 喂入一个采样点，认出指向时返回屏幕坐标和动作方式。
    pub(crate) fn push(&mut self, at_ms: u64, x: i32, y: i32) -> Option<((i32, i32), PointerGesture)> {
        self.trail.push_back((at_ms, x, y));
        while self.trail.front().is_some_and(|(t, _, _)| at_ms - t > CIRCLE_WINDOW_MS) {
            self.trail.pop_front();
        }
        if let Some(center) = self.circle() {
            self.trail.clear();
            self.anchor = center;
            self.dwell = None;
            self.dwell_reported = true;
            return Some((center, PointerGesture::Circle));
        }
        match self.dwell {
            Some((_, dx, dy)) if distance((dx, dy), (x, y)) <= DWELL_RADIUS as f64 => {}
            _ => {
                self.dwell = Some((at_ms, x, y));
                self.dwell_reported = false;
            }
        }
        let (start, dx, dy) = self.dwell?;
        if self.dwell_reported
            || at_ms - start < DWELL_MS
            || distance((dx, dy), self.anchor) <= MOVE_MIN as f64
        {
            return None;
        }
        self.dwell_reported = true;
        self.anchor = (dx, dy);
        Some(((dx, dy), PointerGesture::Dwell))
    }

    fn circle(&self) -> Option<(i32, i32)> {
        let (first, _, _) = *self.trail.front()?;
        let (last, _, _) = *self.trail.back()?;
        if last - first < CIRCLE_WINDOW_MS / 2 {
            return None;
        }
        let path: f64 = self
            .trail
            .iter()
            .zip(self.trail.iter().skip(1))
            .map(|(a, b)| distance((a.1, a.2), (b.1, b.2)))
            .sum();
        let (min_x, max_x) = self.trail.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
        let (min_y, max_y) = self.trail.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| (lo.min(p.2), hi.max(p.2)));
        let diagonal = distance((min_x, min_y), (max_x, max_y));
        let circling = path >= CIRCLE_MIN_PATH
            && diagonal >= DWELL_RADIUS as f64
            && diagonal <= CIRCLE_MAX_DIAGONAL
            && path >= diagonal * CIRCLE_PATH_RATIO;
        circling.then_some(((min_x + max_x) / 2, (min_y + max_y) / 2))
    }
}

fn distance(a: (i32, i32), b: (i32, i32)) -> f64 {
    (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
}

/// 鼠标指向时截取光标周围这么大的区域（宽、高，像素），超出光标所在窗口的部分不截。
/// 截得宽一些，光标所在的那一小段才不容易被截断。
pub(crate) const POINTER_REGION: (i32, i32) = (720, 100);
/// 离光标超过这么多像素的文字不算指着的。
const POINTER_REACH: f32 = 40.0;
/// 截图识别可信度低于这个的文字块不算：截图、动画示意图上常识别出乱码。
const POINTER_MIN_CONFIDENCE: f32 = 0.85;
/// 指文字时光标多停在字的下方一点，免得挡住字：按光标往上挪这么多像素来选行。
const POINTER_LIFT: f32 = 10.0;
/// 光标所在那一小段两边没有标点时，最多取光标左右各这么多字。
const PHRASE_HALF_CHARS: usize = 10;
const WORD_EXTEND_CHARS: usize = 20;
/// 指向取到的一小段至少要有这么多有效字符（字母、数字、汉字），一个字说明不了指的是什么。
const MIN_PHRASE_CHARS: usize = 2;
/// 一小段的分界：标点。英文单词之间的空格不算，「segment-map 免费」要整段取。
const PHRASE_BREAKS: &str = "，,。；;：:、！!？?（）()【】[]「」“”\"|";

/// 从光标周围那块区域识别出的文字里，取光标所在的那一行，再取行里光标所在的那一小段
/// （两边到标点为止）。`at` 是光标在截图里的相对位置，`size` 是截图的像素尺寸。
pub(crate) fn pointed_block(blocks: &[OcrTextBlock], at: (f32, f32), size: (f32, f32)) -> Option<String> {
    let lifted = at.1 - POINTER_LIFT / size.1;
    let gap = |block: &OcrTextBlock| {
        let b = &block.bounds;
        let dx = (b.left - at.0).max(at.0 - b.right).max(0.0) * size.0;
        let dy = (b.top - lifted).max(lifted - b.bottom).max(0.0) * size.1;
        (dx * dx + dy * dy).sqrt()
    };
    let (_, block) = blocks
        .iter()
        .map(|block| (gap(block), block))
        .filter(|(gap, block)| {
            *gap <= POINTER_REACH && block.confidence >= POINTER_MIN_CONFIDENCE && !block.text.trim().is_empty()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let width = block.bounds.right - block.bounds.left;
    let ratio = if width > 0.0 { ((at.0 - block.bounds.left) / width).clamp(0.0, 1.0) } else { 0.5 };
    phrase_at(block.text.trim(), ratio)
}

/// 行里横向位置 `ratio`（0～1）处的那一小段。按字宽估计位置：汉字等全角字按两个半角宽算。
pub(crate) fn phrase_at(line: &str, ratio: f32) -> Option<String> {
    let widths: Vec<f32> = line.chars().map(|c| if c.is_ascii() { 1.0 } else { 2.0 }).collect();
    let target = widths.iter().sum::<f32>() * ratio;
    let mut covered = 0.0;
    let center = widths
        .iter()
        .position(|width| {
            covered += width;
            covered > target
        })
        .unwrap_or(widths.len().saturating_sub(1));
    phrase_around(line, center)
}

/// 行里第 `center` 个字所在的那一小段：两边到标点为止，没有标点时左右各取约 10 个字。
pub(crate) fn phrase_around(line: &str, center: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let center = center.min(chars.len().checked_sub(1)?);
    let is_break = |index: usize| PHRASE_BREAKS.contains(chars[index]);
    // 光标正好落在标点上时，取它左边那一段。
    let center = (0..=center).rev().find(|&index| !is_break(index))?;
    let start = (0..center)
        .rev()
        .take_while(|&index| !is_break(index))
        .take(PHRASE_HALF_CHARS)
        .last()
        .unwrap_or(center);
    let end = (center + 1..chars.len())
        .take_while(|&index| !is_break(index))
        .take(PHRASE_HALF_CHARS)
        .last()
        .unwrap_or(center);
    // 英文按字数截会断在单词中间，两头各补到单词边界（最多再补这么多个字母）。
    let in_word = |index: usize| chars[index].is_ascii_alphanumeric() || matches!(chars[index], '-' | '_' | '.' | '$');
    let start = (0..start)
        .rev()
        .take(WORD_EXTEND_CHARS)
        .take_while(|&index| in_word(index) && in_word(index + 1))
        .last()
        .unwrap_or(start);
    let end = (end + 1..chars.len())
        .take(WORD_EXTEND_CHARS)
        .take_while(|&index| in_word(index) && in_word(index - 1))
        .last()
        .unwrap_or(end);
    // 网页里嵌入的图片、控件在文字里是占位符 U+FFFC，去掉；剩下不到两个有效字符的不算取到。
    let phrase: String = chars[start..=end].iter().filter(|c| **c != '\u{FFFC}').collect::<String>().trim().to_string();
    (meaningful_chars(&phrase) >= MIN_PHRASE_CHARS).then_some(phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resting_cursor_is_not_pointing_but_moving_then_stopping_is() {
        let mut tracker = PointerTracker::new((100, 100));
        assert!((0..30).all(|step| tracker.push(step * 33, 100, 100).is_none()));
        assert!(tracker.push(1_000, 400, 300).is_none());
        let pointed = (0..20).find_map(|step| tracker.push(1_033 + step * 33, 402, 301));
        assert_eq!(pointed, Some(((400, 300), PointerGesture::Dwell)));
        // 同一处继续停着不再重复报告。
        assert!((0..20).all(|step| tracker.push(1_700 + step * 33, 401, 300).is_none()));
    }

    #[test]
    fn circling_around_a_spot_is_pointing() {
        let mut tracker = PointerTracker::new((0, 0));
        let pointed = (0..60).find_map(|step| {
            let angle = step as f64 * 0.5;
            tracker.push(step * 33, 500 + (60.0 * angle.cos()) as i32, 300 + (40.0 * angle.sin()) as i32)
        });
        let ((x, y), gesture) = pointed.expect("绕圈应当被认出");
        assert_eq!(gesture, PointerGesture::Circle);
        assert!((x - 500).abs() <= 10 && (y - 300).abs() <= 10);
    }

    #[test]
    fn pointer_picks_the_text_under_or_nearest_the_cursor() {
        let block = |text: &str, left: f32, top: f32, right: f32, bottom: f32| OcrTextBlock {
            text: text.into(),
            confidence: 0.9,
            bounds: crate::ocr::NormalizedRegion { left, top, right, bottom },
        };
        let blocks = [
            block("左边的按钮", 0.0, 0.4, 0.2, 0.6),
            block("导出设置", 0.45, 0.4, 0.7, 0.6),
        ];
        let size = (POINTER_REGION.0 as f32, POINTER_REGION.1 as f32);
        assert_eq!(pointed_block(&blocks, (0.5, 0.5), size).as_deref(), Some("导出设置"));
        // 截图被窗口边缘裁过时光标不在正中。
        assert_eq!(pointed_block(&blocks, (0.1, 0.5), size).as_deref(), Some("左边的按钮"));
        // 光标落在两段之间时取近的；都太远时不算指着。
        assert_eq!(pointed_block(&[block("近处", 0.52, 0.4, 0.6, 0.6), block("远处", 0.0, 0.0, 0.1, 0.1)], (0.5, 0.5), size).as_deref(), Some("近处"));
        assert_eq!(pointed_block(&[block("远处", 0.0, 0.0, 0.1, 0.1)], (0.5, 0.5), size), None);
    }

    #[test]
    fn pointer_takes_the_phrase_under_the_cursor_in_the_line_above() {
        let block = |text: &str, top: f32, bottom: f32| OcrTextBlock {
            text: text.into(),
            confidence: 0.9,
            bounds: crate::ocr::NormalizedRegion { left: 0.0, top, right: 1.0, bottom },
        };
        let lines = [
            block("核实:segment-map 免费，segment-edit 每张", 0.2, 0.45),
            block("型，并把区域名与平台任务号存入续接引用。", 0.55, 0.8),
        ];
        let size = (POINTER_REGION.0 as f32, POINTER_REGION.1 as f32);
        // 光标停在两行之间、略靠下一行：人指字时光标常在字下方，取上一行。
        assert_eq!(pointed_block(&lines, (0.3, 0.52), size).as_deref(), Some("segment-map 免费"));
        assert_eq!(pointed_block(&lines, (0.75, 0.52), size).as_deref(), Some("segment-edit 每张"));
        // 两边没有标点时只取光标左右各一段。
        assert_eq!(phrase_at(&"字".repeat(40), 0.5).map(|text| text.chars().count()), Some(PHRASE_HALF_CHARS * 2 + 1));
        // 光标落在标点上取它左边那段。
        assert_eq!(phrase_at("甲乙，丙丁", 0.5).as_deref(), Some("甲乙"));
        // 按坐标取到整行时直接给出光标是第几个字。
        let line = "核实:segment-map 免费，segment-edit 每张";
        let at = line.chars().position(|c| c == '每').unwrap();
        assert_eq!(phrase_around(line, at).as_deref(), Some("segment-edit 每张"));
        assert_eq!(phrase_around("", 0), None);
        // 只取到嵌入对象的占位符或一个字时不算取到。
        assert_eq!(phrase_around("\u{FFFC}", 0), None);
        assert_eq!(phrase_around("移", 0), None);
        assert_eq!(phrase_around("\u{FFFC}提示词", 1).as_deref(), Some("提示词"));
        // 英文不断在单词中间。
        let phrase = phrase_at("The quick brown fox jumps over the lazy dog near the riverbank today", 0.5).unwrap();
        let words: Vec<&str> = "The quick brown fox jumps over the lazy dog near the riverbank today".split(' ').collect();
        assert!(phrase.split(' ').all(|word| words.contains(&word)), "{phrase}");
    }
}
