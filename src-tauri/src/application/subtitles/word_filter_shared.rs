//! 实时字幕词语过滤共享契约、归一化与原子持久化（纯标准库 + serde，供主程序与 `sayit-mcp` 共用）。

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const SUBTITLE_FILTER_FILE: &str = "subtitle-filter.json";
pub const MAX_FILTER_FILE_BYTES: u64 = 512 * 1024;
pub const MAX_FILTER_RULES: usize = 500;
pub const MAX_FILTER_TERM_CHARS: usize = 80;
pub const MAX_FILTER_ALIASES_PER_RULE: usize = 20;
pub const MAX_FILTER_REPLACEMENT_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleFilterRule {
    pub id: String,
    pub term: String,
    pub aliases: Vec<String>,
    pub replacement: String,
    pub enabled: bool,
}

impl Default for SubtitleFilterRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            term: String::new(),
            aliases: Vec::new(),
            replacement: String::new(),
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleFilterConfig {
    pub enabled: bool,
    pub filter_original: bool,
    pub filter_translation: bool,
    /// `"stars"`（等长星号）或 `"custom"`（自定义替代词）。
    pub mask_mode: String,
    pub custom_mask: String,
    /// 流式识别未定稿时，暂留句尾可能命中敏感词前缀的片段，避免词组先闪现再被遮挡。
    pub holdback_enabled: bool,
    pub rules: Vec<SubtitleFilterRule>,
}

impl Default for SubtitleFilterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            filter_original: true,
            filter_translation: true,
            mask_mode: "stars".into(),
            custom_mask: "[已屏蔽]".into(),
            holdback_enabled: true,
            rules: Vec::new(),
        }
    }
}

pub fn to_halfwidth(ch: char) -> char {
    match ch {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

/// 仅跳过词内常见的干扰/连接符号；不包含逗号与顿号，避免跨分句拼接误杀。
pub fn is_ignorable_separator(ch: char) -> bool {
    if ch == '\n' || ch == '\r' {
        return false;
    }
    ch.is_whitespace()
        || matches!(
            ch,
            '.' | '_'
                | '-'
                | '·'
                | '•'
                | '・'
                | '\''
                | '’'
                | '"'
                | '`'
                | '/'
                | '\\'
                | '*'
                | '~'
                | '|'
                | '\u{200B}'
                | '\u{200C}'
                | '\u{200D}'
                | '\u{FEFF}'
        )
}

pub fn normalize_key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for raw in text.chars() {
        let hw = to_halfwidth(raw);
        if hw == '\n' || hw == '\r' || is_ignorable_separator(hw) {
            continue;
        }
        for lower in hw.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

pub fn sanitize_config(mut config: SubtitleFilterConfig) -> SubtitleFilterConfig {
    config.mask_mode = if config.mask_mode.trim() == "custom" {
        "custom".into()
    } else {
        "stars".into()
    };
    config.custom_mask = config
        .custom_mask
        .trim()
        .chars()
        .take(MAX_FILTER_REPLACEMENT_CHARS)
        .collect();
    if config.custom_mask.is_empty() {
        config.custom_mask = "[已屏蔽]".into();
    }

    let mut cleaned: Vec<SubtitleFilterRule> =
        Vec::with_capacity(config.rules.len().min(MAX_FILTER_RULES));
    let mut seen_ids = HashSet::new();
    let mut index_by_term_key: HashMap<String, usize> = HashMap::new();

    for (idx, mut rule) in config.rules.into_iter().enumerate() {
        rule.term = rule
            .term
            .trim()
            .chars()
            .take(MAX_FILTER_TERM_CHARS)
            .collect();
        let term_key = normalize_key(&rule.term);
        if rule.term.is_empty() || term_key.is_empty() {
            continue;
        }
        rule.replacement = rule
            .replacement
            .trim()
            .chars()
            .take(MAX_FILTER_REPLACEMENT_CHARS)
            .collect();

        if let Some(&existing_idx) = index_by_term_key.get(&term_key) {
            let existing = &mut cleaned[existing_idx];
            let mut seen_aliases: HashSet<String> = existing
                .aliases
                .iter()
                .map(|a| normalize_key(a))
                .collect();
            seen_aliases.insert(term_key);
            for alias in rule.aliases {
                if existing.aliases.len() >= MAX_FILTER_ALIASES_PER_RULE {
                    break;
                }
                let trimmed: String = alias
                    .trim()
                    .chars()
                    .take(MAX_FILTER_TERM_CHARS)
                    .collect();
                let key = normalize_key(&trimmed);
                if trimmed.is_empty() || key.is_empty() || !seen_aliases.insert(key) {
                    continue;
                }
                existing.aliases.push(trimmed);
            }
            if !rule.replacement.is_empty() {
                existing.replacement = rule.replacement;
            }
            existing.enabled = rule.enabled;
            continue;
        }

        let mut seen_aliases = HashSet::new();
        seen_aliases.insert(term_key.clone());
        let mut aliases = Vec::new();
        for alias in rule.aliases {
            let trimmed: String = alias
                .trim()
                .chars()
                .take(MAX_FILTER_TERM_CHARS)
                .collect();
            let key = normalize_key(&trimmed);
            if trimmed.is_empty() || key.is_empty() || !seen_aliases.insert(key) {
                continue;
            }
            aliases.push(trimmed);
            if aliases.len() >= MAX_FILTER_ALIASES_PER_RULE {
                break;
            }
        }
        rule.aliases = aliases;

        let id = rule.id.trim().to_string();
        rule.id = if id.is_empty() || !seen_ids.insert(id.clone()) {
            let generated = format!("sf-{idx}-{}", uuid::Uuid::new_v4().simple());
            seen_ids.insert(generated.clone());
            generated
        } else {
            id
        };

        let next_idx = cleaned.len();
        index_by_term_key.insert(term_key, next_idx);
        cleaned.push(rule);
        if cleaned.len() >= MAX_FILTER_RULES {
            break;
        }
    }
    config.rules = cleaned;
    config
}

pub fn write_filter_config_atomically(
    path: &Path,
    config: &SubtitleFilterConfig,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败：{e}"))?;
    }
    let payload = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!(
        "json.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));

    let write_res = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| format!("创建临时配置文件失败：{e}"))?;
        file.write_all(&payload)
            .map_err(|e| format!("写入字幕过滤配置失败：{e}"))?;
        file.sync_all()
            .map_err(|e| format!("落盘字幕过滤配置失败：{e}"))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(err) = replace_file_atomically(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn replace_file_atomically(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_wide: Vec<u16> = source
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| format!("原子保存字幕过滤配置失败：{e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(source, destination).map_err(|e| format!("原子保存字幕过滤配置失败：{e}"))?;
        if let Some(parent) = destination.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }
}
