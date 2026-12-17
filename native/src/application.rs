// 两个桌面入口共用规则数据和执行顺序。字幕过滤配置的落盘只由主线入口使用。
#[path = "../../src-tauri/src/providers/local_asr/itn.rs"]
mod itn;
#[path = "../../src-tauri/src/application/local_rules_engine.rs"]
pub mod local_rules_engine;
#[path = "../../src-tauri/src/application/local_rules_schema.rs"]
pub mod local_rules_schema;

use local_rules_engine::{ApplyOptions, apply_local_rules, validate_local_rule};
use local_rules_schema::LocalRule;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Binding {
    pub key: String,
    pub hold: bool,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<Binding>")]
pub struct Shortcuts(pub Vec<Binding>);
impl Shortcuts {
    pub const LIMIT: usize = 5;
}
impl TryFrom<Vec<Binding>> for Shortcuts {
    type Error = &'static str;
    fn try_from(keys: Vec<Binding>) -> Result<Self, Self::Error> {
        if !(1..=Self::LIMIT).contains(&keys.len()) {
            return Err("听写快捷键数量无效");
        }
        Ok(Self(keys))
    }
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self(vec![Binding {
            key: "mod+shift+d".into(),
            hold: false,
        }])
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub pro: bool,
    pub shortcuts: Shortcuts,
    pub assistant_keys: [String; 3],
    pub theme: usize,
    pub accent: usize,
    pub digits: bool,
    pub media_rules: bool,
    pub rules: bool,
    pub substitutions: String,
    pub vocabulary: String,
    pub context: String,
    pub level: usize,
    pub polish: bool,
    pub language: usize,
    #[serde(rename = "caption_size", skip_serializing)]
    pub legacy_size: Option<usize>,
    pub style: CaptionStyle,
    pub filter_captions: bool,
    pub filtered_words: String,
    pub summary_style: usize,
    pub history: bool,
    pub mic: String,
    pub caption_output: Option<String>,
    pub models: String,
    pub services: Vec<Service>,
    pub routes: std::collections::BTreeMap<String, String>,
    pub snippets: Vec<Snippet>,
    pub snippets_enabled: bool,
    pub profiles: Vec<Profile>,
    pub caption_bilingual: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CaptionStyle {
    pub translate: bool,
    pub translation_layout: usize,
    pub scroll: usize,
    pub lines: i32,
    pub size: i32,
    pub width: i32,
    pub opacity: i32,
    pub radius: i32,
    pub offset: i32,
    pub position: usize,
    #[serde(deserialize_with = "read_font")]
    pub font: String,
    pub motion_curve: usize,
    pub fade_curve: usize,
    pub ink: u32,
    pub back: u32,
    pub motion: bool,
    pub fade: bool,
    pub motion_ms: i32,
    pub fade_ms: i32,
}
pub const COMMON_FONTS: [&str; 4] = if cfg!(windows) {
    ["Microsoft YaHei", "SimHei", "KaiTi", "Segoe UI"]
} else {
    [
        "PingFang SC",
        "Hiragino Sans GB",
        "Heiti SC",
        "Helvetica Neue",
    ]
};

fn read_font<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum SavedFont {
        Index(usize),
        Family(String),
    }
    Ok(
        match <SavedFont as serde::Deserialize>::deserialize(input)? {
            SavedFont::Index(i) => COMMON_FONTS[i.min(COMMON_FONTS.len() - 1)].into(),
            SavedFont::Family(v) => v,
        },
    )
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            translate: false,
            translation_layout: 0,
            scroll: 0,
            lines: 1,
            size: 26,
            width: 46,
            opacity: 72,
            radius: 18,
            offset: 12,
            position: 0,
            font: COMMON_FONTS[0].into(),
            motion_curve: 0,
            fade_curve: 0,
            ink: 0xffffff,
            back: 0x05070a,
            motion: false,
            fade: false,
            motion_ms: 120,
            fade_ms: 180,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Service {
    pub id: String,
    pub endpoint: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Snippet {
    pub trigger: String,
    pub content: String,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub name: String,
    pub polish: bool,
    pub level: usize,
    pub digits: bool,
    pub rules: bool,
    pub context: String,
}
pub const LANGUAGES: [&str; 7] = ["英文", "中文", "日文", "韩文", "法文", "德文", "西班牙文"];

impl Preferences {
    pub fn subtitle_rules(&self) -> Vec<LocalRule> {
        if !self.filter_captions {
            return Vec::new();
        }
        self.filtered_words
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .enumerate()
            .map(|(i, word)| LocalRule {
                id: i.to_string(),
                mode: "find".into(),
                find: word.to_owned(),
                flags: "gi".into(),
                ..Default::default()
            })
            .collect()
    }
    pub fn snippet(&self, raw: &str) -> Option<String> {
        if !self.snippets_enabled {
            return None;
        }
        let key = raw
            .trim()
            .trim_end_matches(['。', '！', '？', '.', '!', '?']);
        self.snippets
            .iter()
            .find(|v| v.trigger.trim() == key && !key.is_empty())
            .map(|v| v.content.clone())
    }
    pub fn process(&self, raw: &str) -> Result<String, String> {
        let text = if self.digits {
            itn::apply_chinese_itn(raw)
        } else {
            raw.to_owned()
        };
        if !self.rules {
            return Ok(text);
        }
        self.apply_rules(&text)
    }
    pub fn apply_rules(&self, text: &str) -> Result<String, String> {
        let mut rules = Vec::new();
        for (i, line) in self.substitutions.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let invalid = || format!("第 {} 行需要填写查找内容和 →", i + 1);
            let (from, to) = line.split_once('→').ok_or_else(invalid)?;
            let from = from.trim();
            if from.is_empty() {
                return Err(invalid());
            }
            let mut rule = LocalRule {
                id: i.to_string(),
                replacement: to.trim().to_owned(),
                ..Default::default()
            };
            if let Some(pattern) = from.strip_prefix("正则:") {
                if pattern.is_empty() {
                    return Err(invalid());
                }
                rule.mode = "regex".into();
                rule.pattern = pattern.to_owned();
            } else {
                rule.mode = "find".into();
                rule.find = from.to_owned();
            }
            validate_local_rule(&rule).map_err(|e| format!("第 {} 行　{e}", i + 1))?;
            rules.push(rule);
        }
        apply_local_rules(text, &rules, &ApplyOptions::dictation())
    }
}

pub fn caption_text(text: &str, rules: &[LocalRule], partial: bool) -> Result<String, String> {
    apply_local_rules(
        text,
        rules,
        &ApplyOptions::subtitle_filter("stars", "", partial, true),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Dictation,
    Captions,
    Transcript,
    Assistant,
    Models,
    Lexicon,
    History,
    Settings,
}

impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dictation => "语音输入",
            Self::Captions => "字幕工具",
            Self::Transcript => "录音转写",
            Self::Assistant => "智能助手",
            Self::Models => "模型与服务",
            Self::Lexicon => "个人词库",
            Self::History => "历史记录",
            Self::Settings => "设置",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Layout {
    Single,
    #[default]
    Split,
    Pro,
}

impl Layout {
    pub fn resolve(self, width: f32, preferred: bool, desktop: bool) -> Self {
        if !desktop || width < 720.0 {
            Self::Single
        } else if preferred && (width >= 800.0 || self == Self::Pro) {
            Self::Pro
        } else {
            Self::Split
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

pub fn parse_subtitles(input: &str) -> Result<Vec<Cue>, String> {
    fn stamp(value: &str) -> Option<u64> {
        let (clock, frac) = value.split_once([',', '.'])?;
        if !(1..=3).contains(&frac.len()) {
            return None;
        }
        let mut fields = clock.rsplit(':');
        let sec = fields.next()?.parse::<u64>().ok()?;
        let min = fields.next()?.parse::<u64>().ok()?;
        let hour = fields.next().unwrap_or("0").parse::<u64>().ok()?;
        if sec >= 60 || min >= 60 || hour > 99 || fields.next().is_some() {
            return None;
        }
        Some(
            ((hour * 60 + min) * 60 + sec) * 1000
                + frac.parse::<u64>().ok()? * 10u64.pow(3 - frac.len() as u32),
        )
    }
    let normalized = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let cues = normalized
        .split("\n\n")
        .filter_map(|block| {
            let mut lines = block.trim().lines().map(str::trim);
            let first = lines.next()?;
            if first.starts_with("NOTE") || first.starts_with("WEBVTT") {
                return None;
            }
            let time = if first.contains("-->") {
                first
            } else {
                lines.next()?
            };
            let (start, end) = time.split_once("-->")?;
            let start = stamp(start.trim())?;
            let end = stamp(end.split_whitespace().next()?)?;
            if end <= start {
                return None;
            }
            // 编辑器用换行分隔条目，条目内换行保留为 Unicode 行分隔符。
            let text = lines.collect::<Vec<_>>().join("\u{2028}");
            (!text.is_empty()).then_some(Cue { start, end, text })
        })
        .collect::<Vec<_>>();
    if cues.is_empty() {
        return Err("未在该文件中解析出有效字幕条目，请确认是标准 SRT 或 VTT 格式".into());
    }
    Ok(cues)
}

#[path = "../../src-tauri/src/text_align/mod.rs"]
mod text_align;

pub fn edited_track(track: &[Cue], edited: &str) -> Result<Vec<Cue>, String> {
    let lines: Vec<_> = edited.lines().collect();
    if lines.len() != track.len() || track.is_empty() || lines.iter().any(|v| v.trim().is_empty()) {
        return Err("请保留每个识别片段一行，或导出纯文本".into());
    }
    Ok(track
        .iter()
        .zip(lines)
        .map(|(cue, line)| Cue {
            start: cue.start,
            end: cue.end,
            text: line.into(),
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    Save,
    Split,
    Join,
}

pub fn change_cue(
    mut track: Vec<Cue>,
    i: usize,
    start: &str,
    end: &str,
    value: &str,
    change: Change,
) -> Result<Vec<Cue>, String> {
    let (Ok(a), Ok(b)) = (start.trim().parse::<u64>(), end.trim().parse::<u64>()) else {
        return Err("时间应为整数毫秒".into());
    };
    let text = value
        .trim()
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}'], "\n");
    if text.is_empty() {
        return Err("字幕不能为空".into());
    }
    if a >= b
        || b >= 360000000
        || (i > 0 && a < track[i - 1].end)
        || track.get(i + 1).is_some_and(|c| b > c.start)
    {
        return Err("请检查起止时间及相邻字幕是否重叠".into());
    }
    track[i] = Cue {
        start: a,
        end: b,
        text: text.replace('\n', "\u{2028}"),
    };
    match change {
        Change::Save => {}
        Change::Split => {
            let (first, rest) = text.split_once('\n').ok_or("请在要拆分的位置换行")?;
            if b - a < 2 {
                return Err("时间过短，无法拆分".into());
            }
            let first = first.trim();
            let rest = rest.trim();
            let n = first.chars().count() as u64;
            let mid = a + ((b - a) * n / (n + rest.chars().count() as u64)).clamp(1, b - a - 1);
            track[i].end = mid;
            track[i].text = first.into();
            track.insert(
                i + 1,
                Cue {
                    start: mid,
                    end: b,
                    text: rest.replace('\n', "\u{2028}"),
                },
            );
        }
        Change::Join => {
            if i + 1 == track.len() {
                return Err("没有下一条可合并".into());
            }
            let next = track.remove(i + 1);
            let cue = &mut track[i];
            cue.end = next.end;
            if cue
                .text
                .ends_with(|c: char| c.is_ascii_alphanumeric() || ",.!?;:".contains(c))
                && next.text.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                cue.text.push(' ')
            }
            cue.text.push_str(&next.text);
        }
    }
    Ok(track)
}

pub fn short_clock(ms: u64) -> String {
    let sec = ms / 1000;
    let mmss = format!("{:02}:{:02}", (sec / 60) % 60, sec % 60);
    if sec >= 3600 {
        format!("{}:{mmss}", sec / 3600)
    } else {
        mmss
    }
}

pub fn transcript_text(
    title: &str,
    cues: &[Cue],
    edited: &str,
    markdown: bool,
    timestamps: bool,
) -> Result<String, String> {
    if edited.trim().is_empty() {
        return Err("请先转写音频".into());
    }
    let mut out = if markdown {
        format!("# {title}\n\n")
    } else {
        String::new()
    };
    if timestamps {
        let track =
            edited_track(cues, edited).map_err(|_| "请保留每个识别片段一行，或取消包含时间戳")?;
        for (i, cue) in track.iter().enumerate() {
            if i > 0 {
                out.push_str("\n\n")
            }
            let at = short_clock(cue.start);
            if markdown {
                out.push_str(&format!("**[{at}]** "))
            } else {
                out.push_str(&format!("[{at}]："))
            }
            out.push_str(&cue.text.replace('\u{2028}', "\n"))
        }
    } else {
        out.push_str(
            &edited
                .lines()
                .collect::<Vec<_>>()
                .join("\n\n")
                .replace('\u{2028}', "\n"),
        );
    }
    out.push('\n');
    Ok(out)
}

pub fn align(track: &[Cue], text: &str, script: &str) -> Result<Vec<Cue>, String> {
    let words = edited_track(track, text)?
        .into_iter()
        .map(|cue| text_align::AlignWord {
            begin_time: cue.start,
            end_time: cue.end,
            text: cue.text,
        })
        .collect::<Vec<_>>();
    let lines = script
        .lines()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(String::from)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err("请先填写文稿".into());
    }
    Ok(text_align::align_script(&words, &lines)?
        .lines
        .into_iter()
        .map(|v| Cue {
            start: v.begin_ms,
            end: v.end_ms,
            text: v.text,
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Export {
    Text,
    Srt,
    Vtt,
}

pub fn export_text(cues: &[Cue], edited: &str, format: Export) -> Result<String, String> {
    if format == Export::Text {
        return Ok(edited.replace('\u{2028}', "\n"));
    }
    let track = edited_track(cues, edited)?;
    let sep = if format == Export::Vtt { '.' } else { ',' };
    let stamp = |ms: u64| {
        format!(
            "{:02}:{:02}:{:02}{sep}{:03}",
            ms / 3600000,
            ms / 60000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut out = String::new();
    if format == Export::Vtt {
        out.push_str("WEBVTT\r\n\r\n")
    }
    out.extend(track.iter().enumerate().map(|(i, cue)| {
        format!(
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            i + 1,
            stamp(cue.start),
            stamp(cue.end),
            cue.text.replace('\u{2028}', "\r\n")
        )
    }));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_font_names_survive_reordering_the_system_list() {
        let old: CaptionStyle = serde_json::from_str(r#"{"font":1}"#).unwrap();
        assert_eq!(old.font, COMMON_FONTS[1]);
        let new = CaptionStyle {
            font: "示例字体".into(),
            ..old
        };
        assert_eq!(
            serde_json::from_str::<CaptionStyle>(&serde_json::to_string(&new).unwrap()).unwrap(),
            new
        );
    }
    #[test]
    fn split_and_join_keep_edited_time_and_word_boundaries() {
        let before =
            parse_subtitles("00:01.000 --> 00:03.000\nhello world\n\n00:04.000 --> 00:05.000\nend")
                .unwrap();
        assert!(change_cue(before.clone(), 0, "1000", "4300", "bad", Change::Save).is_err());
        let split = change_cue(before, 0, "1200", "3200", "hello\r\nworld", Change::Split).unwrap();
        assert_eq!(split[0].end, 2200);
        assert_eq!(split[1].start, 2200);
        let joined = change_cue(split, 0, "1200", "2200", "hello", Change::Join).unwrap();
        assert_eq!(
            joined[0],
            Cue {
                start: 1200,
                end: 3200,
                text: "hello world".into()
            }
        );
    }

    #[test]
    fn transcript_export_uses_the_edited_dialogue_and_optional_clock() {
        let track = parse_subtitles("01:02:03.400 --> 01:02:05.000\n初稿").unwrap();
        assert_eq!(
            transcript_text("会议", &track, "校对", true, true).unwrap(),
            "# 会议\n\n**[1:02:03]** 校对\n"
        );
        assert_eq!(
            transcript_text("会议", &track, "校对", false, true).unwrap(),
            "[1:02:03]：校对\n"
        );
        assert!(transcript_text("会议", &track, "校\n对", false, true).is_err());
        assert_eq!(
            transcript_text("会议", &track, "校\n对", false, false).unwrap(),
            "校\n\n对\n"
        );
    }
    #[test]
    fn resizing_preserves_preference_without_chatter() {
        use Layout::*;
        let mut mode = Pro;
        for (width, expected) in [(720., Pro), (719., Single), (750., Split), (800., Pro)] {
            mode = mode.resolve(width, true, true);
            assert_eq!(mode, expected);
        }
        assert_eq!(mode.resolve(1024., false, true), Split);
        assert_eq!(mode.resolve(1024., true, false), Single);
    }
    #[test]
    fn imported_cues_preserve_multiline_text_and_short_vtt_timestamps() {
        let cues = parse_subtitles("WEBVTT\n\n00:01.500 --> 00:01.620\n示例甲\n示例乙\n").unwrap();
        let out = export_text(&cues, &cues[0].text, Export::Srt).unwrap();
        assert!(out.contains("00:00:01,500 --> 00:00:01,620\r\n示例甲\r\n示例乙"));
        assert_eq!(parse_subtitles(&out).unwrap(), cues);
        let vtt = export_text(&cues, &cues[0].text, Export::Vtt).unwrap();
        assert!(vtt.starts_with("WEBVTT\r\n\r\n1\r\n00:00:01.500"));
        assert_eq!(parse_subtitles(&vtt).unwrap(), cues);
        assert!(parse_subtitles("无时间码").is_err());
    }
    #[test]
    fn alignment_uses_corrected_subtitles_and_preserves_script_lines() {
        let track = parse_subtitles("1\n00:00:01,000 --> 00:00:03,000\n示例字幕").unwrap();
        let result = align(&track, "示例文稿", "示例\n文稿").unwrap();
        assert_eq!(
            result.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["示例", "文稿"]
        );
        assert!(result[0].start < result[0].end && result[0].end <= result[1].start);
        assert!(align(&track, "示例\n文稿", "示例文稿").is_err());
    }
    #[test]
    fn snippets_require_the_full_utterance_and_an_enabled_switch() {
        let mut p = Preferences::default();
        p.snippets.push(Snippet {
            trigger: "演示短语".into(),
            content: "示例".into(),
        });
        assert!(p.snippet("演示短语").is_none());
        p.snippets_enabled = true;
        assert_eq!(p.snippet("演示短语。").as_deref(), Some("示例"));
        assert!(p.snippet("这是演示短语").is_none());
    }
    #[test]
    fn edited_cues_keep_timing() {
        let cues = [Cue {
            start: 3723004,
            end: 3723999,
            text: "示例".into(),
        }];
        assert!(
            export_text(&cues, "改稿", Export::Srt)
                .unwrap()
                .contains("01:02:03,004 --> 01:02:03,999\r\n改稿")
        );
        assert!(export_text(&cues, "甲\n乙", Export::Srt).is_err());
    }
    #[test]
    fn captions_mask_final_and_in_progress_text() {
        let p = Preferences {
            filter_captions: true,
            filtered_words: "测试词".into(),
            ..Default::default()
        };
        let rules = p.subtitle_rules();
        assert_eq!(
            caption_text("示例测试词", &rules, false).unwrap(),
            "示例***"
        );
        assert!(
            !caption_text("示例测试", &rules, true)
                .unwrap()
                .contains("测试")
        );
        assert_eq!(p.process("测试词").unwrap(), "测试词");
    }
    #[test]
    fn find_and_regex_share_the_dictation_pipeline() {
        let p = Preferences {
            rules: true,
            substitutions: "示列 → 示例\n正则:示例(\\d+) → 样本$1".into(),
            ..Default::default()
        };
        assert_eq!(p.process("示列42").unwrap(), "样本42");
    }
}
