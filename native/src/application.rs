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
    pub theme: usize,
    pub digits: bool,
    pub rules: bool,
    pub substitutions: String,
    pub vocabulary: String,
    pub context: String,
    pub level: usize,
    pub polish: bool,
    pub language: usize,
    pub caption_size: usize,
    pub filter_captions: bool,
    pub filtered_words: String,
    pub summary_style: usize,
    pub history: bool,
    pub mic: String,
    pub models: String,
}

pub const LANGUAGES: [&str; 3] = ["英文", "中文", "日文"];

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
    pub fn process(&self, raw: &str) -> Result<String, String> {
        let text = if self.digits {
            itn::apply_chinese_itn(raw)
        } else {
            raw.to_owned()
        };
        if !self.rules {
            return Ok(text);
        }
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
        apply_local_rules(&text, &rules, &ApplyOptions::dictation())
    }
}

pub fn caption_text(text: &str, rules: &[LocalRule], partial: bool) -> Result<String, String> {
    apply_local_rules(
        text,
        rules,
        &ApplyOptions::subtitle_filter("stars", "", partial, true),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
            Self::Models => "本地模型",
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
    let lines: Vec<_> = edited.lines().collect();
    if lines.len() != cues.len() || cues.is_empty() || lines.iter().any(|s| s.trim().is_empty()) {
        return Err("请保留每个识别片段一行，或导出纯文本".into());
    }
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
    out.extend(cues.iter().zip(lines).enumerate().map(|(i, (cue, line))| {
        format!(
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            i + 1,
            stamp(cue.start),
            stamp(cue.end),
            line.replace('\u{2028}', "\r\n")
        )
    }));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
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
