//! 本地规则与实时字幕过滤共享 Schema、标志校验、模糊键归一化与原子持久化。
//!
//! 零 Tauri / 正则依赖，供主程序（听写本地规则、实时字幕过滤）与 `sayit-mcp` 共用，保证单一事实来源。

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const SUBTITLE_FILTER_FILE: &str = "subtitle-filter.json";
pub const MAX_FILTER_FILE_BYTES: u64 = 512 * 1024;
pub const MAX_FILTER_RULES: usize = 500;
pub const MAX_FILTER_TERM_CHARS: usize = 160;
pub const MAX_FILTER_ALIASES_PER_RULE: usize = 20;
pub const MAX_FILTER_BLACKLIST_PER_RULE: usize = 20;
pub const MAX_FILTER_REPLACEMENT_CHARS: usize = 128;

pub fn default_rule_flags() -> String {
    "g".into()
}

/// 听写「本地规则」与实时字幕「过滤」共用的规则数据结构。
///
/// - `mode == "find"`：查找替换（支持 `find`、别名 `aliases`、上下文黑名单 `blacklist`、大小写标志 `i`）。
/// - `mode != "find"`（默认 `"regex"`）：正则表达式替换（支持 `pattern`、`flags` `g/i/m/s`、`$1` 反向引用与 `blacklist`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalRule {
    pub id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `"find"` 或 `"regex"`（兼容旧数据为空时按 `find` 非空推断为 `"find"`，否则 `"regex"`）。
    pub mode: String,
    /// `mode == "find"` 时的主查找词（兼容早期 `subtitle-filter.json` 的 `term` 字段名）。
    #[serde(alias = "term")]
    pub find: String,
    /// 查找替换的额外别名（与 `find` 一起命中同一目标替换词）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// 上下文黑名单：句中出现任一词时跳过本条规则。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blacklist: Vec<String>,
    pub pattern: String,
    #[serde(default = "default_rule_flags")]
    pub flags: String,
    pub replacement: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub builtin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Default for LocalRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            name: String::new(),
            mode: String::new(),
            find: String::new(),
            aliases: Vec::new(),
            blacklist: Vec::new(),
            pattern: String::new(),
            flags: default_rule_flags(),
            replacement: String::new(),
            builtin: false,
            note: None,
        }
    }
}

impl LocalRule {
    pub fn is_find_mode(&self) -> bool {
        self.mode == "find" || (self.mode.is_empty() && !self.find.is_empty() && self.pattern.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleFilterConfig {
    pub enabled: bool,
    pub filter_original: bool,
    pub filter_translation: bool,
    /// `"stars"`（等长星号）或 `"custom"`（自定义替代词）。仅在 `find` 规则的 `replacement` 为空时兜底。
    pub mask_mode: String,
    pub custom_mask: String,
    /// 流式识别或流式翻译未定稿时，暂留句尾可能命中查找词前缀的片段，避免词组先闪现再被遮挡。
    pub holdback_enabled: bool,
    pub rules: Vec<LocalRule>,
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

pub fn validate_rule_flags(rule: &LocalRule) -> Result<String, String> {
    let mut prefix = String::new();
    for flag in rule.flags.chars() {
        match flag {
            'g' | 'u' => {}
            'i' => prefix.push_str("(?i)"),
            'm' => prefix.push_str("(?m)"),
            's' => prefix.push_str("(?s)"),
            other => return Err(format!("规则 {} 使用不支持的 JS 标志：{other}", rule.id)),
        }
    }
    Ok(prefix)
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

pub fn normalize_fuzzy_key(text: &str) -> String {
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

fn sanitize_term_list(items: Vec<String>, limit: usize, exclude_key: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    if let Some(key) = exclude_key {
        seen.insert(key.to_string());
    }
    let mut out = Vec::new();
    for item in items {
        let trimmed: String = item.trim().chars().take(MAX_FILTER_TERM_CHARS).collect();
        let key = normalize_fuzzy_key(&trimmed);
        if trimmed.is_empty() || key.is_empty() || !seen.insert(key) {
            continue;
        }
        out.push(trimmed);
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn sanitize_flags(raw: &str, default_ignore_case: bool) -> String {
    let mut has_g = false;
    let mut has_i = false;
    let mut has_m = false;
    let mut has_s = false;
    for ch in raw.chars() {
        match ch {
            'g' => has_g = true,
            'i' => has_i = true,
            'm' => has_m = true,
            's' => has_s = true,
            _ => {}
        }
    }
    if raw.trim().is_empty() {
        return if default_ignore_case {
            "gi".into()
        } else {
            "g".into()
        };
    }
    let mut out = String::new();
    if has_g {
        out.push('g');
    }
    if has_i {
        out.push('i');
    }
    if has_m {
        out.push('m');
    }
    if has_s {
        out.push('s');
    }
    if out.is_empty() {
        if default_ignore_case {
            "gi".into()
        } else {
            "g".into()
        }
    } else {
        out
    }
}

pub fn sanitize_subtitle_filter_config(mut config: SubtitleFilterConfig) -> SubtitleFilterConfig {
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

    let mut cleaned: Vec<LocalRule> = Vec::with_capacity(config.rules.len().min(MAX_FILTER_RULES));
    let mut seen_ids = HashSet::new();
    let mut find_index_by_key: HashMap<String, usize> = HashMap::new();

    for (idx, mut rule) in config.rules.into_iter().enumerate() {
        let is_find = rule.is_find_mode();
        rule.builtin = false;
        rule.replacement = rule
            .replacement
            .chars()
            .take(MAX_FILTER_REPLACEMENT_CHARS)
            .collect();
        rule.blacklist = sanitize_term_list(rule.blacklist, MAX_FILTER_BLACKLIST_PER_RULE, None);

        let id = rule.id.trim().to_string();
        rule.id = if id.is_empty() || !seen_ids.insert(id.clone()) {
            let generated = format!("sf-{idx}-{}", uuid::Uuid::new_v4().simple());
            seen_ids.insert(generated.clone());
            generated
        } else {
            id
        };

        if is_find {
            rule.mode = "find".into();
            rule.pattern.clear();
            rule.find = rule
                .find
                .trim()
                .chars()
                .take(MAX_FILTER_TERM_CHARS)
                .collect();
            let find_key = normalize_fuzzy_key(&rule.find);
            // 允许界面刚点击“新增查找词”时的空白草稿保留（find == ""），但丢弃纯分隔符垃圾词（如 "---"）。
            if !rule.find.is_empty() && find_key.is_empty() {
                continue;
            }
            rule.flags = sanitize_flags(&rule.flags, true);
            rule.replacement = rule.replacement.trim().to_string();

            if !find_key.is_empty() {
                if let Some(&existing_idx) = find_index_by_key.get(&find_key) {
                    let existing = &mut cleaned[existing_idx];
                    let mut combined_aliases = std::mem::take(&mut existing.aliases);
                    combined_aliases.extend(rule.aliases);
                    existing.aliases = sanitize_term_list(
                        combined_aliases,
                        MAX_FILTER_ALIASES_PER_RULE,
                        Some(&find_key),
                    );
                    let mut combined_bl = std::mem::take(&mut existing.blacklist);
                    combined_bl.extend(rule.blacklist);
                    existing.blacklist =
                        sanitize_term_list(combined_bl, MAX_FILTER_BLACKLIST_PER_RULE, None);
                    if !rule.replacement.is_empty() {
                        existing.replacement = rule.replacement;
                    }
                    existing.flags = rule.flags;
                    existing.enabled = rule.enabled;
                    continue;
                }
                rule.aliases =
                    sanitize_term_list(rule.aliases, MAX_FILTER_ALIASES_PER_RULE, Some(&find_key));
                let next_idx = cleaned.len();
                find_index_by_key.insert(find_key, next_idx);
            } else {
                rule.aliases = sanitize_term_list(rule.aliases, MAX_FILTER_ALIASES_PER_RULE, None);
            }
        } else {
            rule.mode = "regex".into();
            rule.find.clear();
            rule.aliases.clear();
            rule.name = rule
                .name
                .trim()
                .chars()
                .take(MAX_FILTER_TERM_CHARS)
                .collect();
            rule.pattern = rule.pattern.chars().take(1024).collect();
            rule.flags = sanitize_flags(&rule.flags, false);
        }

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
        std::fs::rename(source, destination)
            .map_err(|e| format!("原子保存字幕过滤配置失败：{e}"))?;
        if let Some(parent) = destination.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }
}
