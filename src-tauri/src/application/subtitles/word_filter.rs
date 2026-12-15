//! 实时字幕本地词语过滤引擎与热重载缓存。
//!
//! 唯一持久化文件：`<data_root>/subtitle-filter.json`（主程序与 `sayit-mcp` 共用同一份文件）。
//! 运行中检测到文件修改时间或大小变化时自动热重载，支持外部 MCP 在直播中途无感切换词库。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use tauri::AppHandle;

pub(crate) use super::word_filter_shared::{
    is_ignorable_separator, sanitize_config, to_halfwidth, write_filter_config_atomically,
    SubtitleFilterConfig, MAX_FILTER_FILE_BYTES, SUBTITLE_FILTER_FILE,
};
#[cfg(test)]
pub(crate) use super::word_filter_shared::SubtitleFilterRule;

const STAT_POLL_INTERVAL: Duration = Duration::from_millis(800);

#[derive(Clone, Debug)]
struct CompiledPattern {
    chars: Vec<char>,
    starts_ascii_alnum: bool,
    ends_ascii_alnum: bool,
    replacement: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CompiledWordFilter {
    config: SubtitleFilterConfig,
    patterns: Vec<CompiledPattern>,
    max_pattern_len: usize,
}

#[derive(Clone, Copy, Debug)]
struct NormChar {
    ch: char,
    byte_start: usize,
    byte_end: usize,
}

fn normalize_stream(text: &str) -> Vec<NormChar> {
    let mut out = Vec::with_capacity(text.len());
    for (byte_start, raw) in text.char_indices() {
        let byte_end = byte_start + raw.len_utf8();
        let hw = to_halfwidth(raw);
        if hw == '\n' || hw == '\r' {
            out.push(NormChar {
                ch: '\n',
                byte_start,
                byte_end,
            });
            continue;
        }
        if is_ignorable_separator(hw) {
            continue;
        }
        for lower in hw.to_lowercase() {
            out.push(NormChar {
                ch: lower,
                byte_start,
                byte_end,
            });
        }
    }
    out
}

fn left_boundary_ok(text: &str, byte_start: usize, starts_ascii_alnum: bool) -> bool {
    if !starts_ascii_alnum || byte_start == 0 {
        return true;
    }
    let Some(prev) = text[..byte_start].chars().next_back() else {
        return true;
    };
    !to_halfwidth(prev).is_ascii_alphanumeric()
}

fn right_boundary_ok(text: &str, byte_end: usize, ends_ascii_alnum: bool) -> bool {
    if !ends_ascii_alnum || byte_end >= text.len() {
        return true;
    }
    let Some(next) = text[byte_end..].chars().next() else {
        return true;
    };
    !to_halfwidth(next).is_ascii_alphanumeric()
}

impl CompiledWordFilter {
    pub(crate) fn from_config(config: SubtitleFilterConfig) -> Self {
        let config = sanitize_config(config);
        let mut patterns = Vec::new();
        for rule in &config.rules {
            if !rule.enabled {
                continue;
            }
            let replacement = (!rule.replacement.is_empty()).then(|| rule.replacement.clone());
            for phrase in std::iter::once(&rule.term).chain(rule.aliases.iter()) {
                let chars: Vec<char> = normalize_stream(phrase)
                    .into_iter()
                    .filter(|item| item.ch != '\n')
                    .map(|item| item.ch)
                    .collect();
                if chars.is_empty() {
                    continue;
                }
                let starts_ascii_alnum = chars[0].is_ascii_alphanumeric();
                let ends_ascii_alnum = chars.last().is_some_and(|c| c.is_ascii_alphanumeric());
                patterns.push(CompiledPattern {
                    chars,
                    starts_ascii_alnum,
                    ends_ascii_alnum,
                    replacement: replacement.clone(),
                });
            }
        }
        // 长词优先匹配，避免短别名先吞掉长词组的一半。
        patterns.sort_by(|a, b| b.chars.len().cmp(&a.chars.len()));
        let max_pattern_len = patterns.first().map_or(0, |p| p.chars.len());
        Self {
            config,
            patterns,
            max_pattern_len,
        }
    }

    pub(crate) fn config(&self) -> &SubtitleFilterConfig {
        &self.config
    }

    fn mask_for(&self, pattern: &CompiledPattern) -> String {
        if let Some(custom) = &pattern.replacement {
            return custom.clone();
        }
        if self.config.mask_mode == "custom" {
            return self.config.custom_mask.clone();
        }
        "*".repeat(pattern.chars.len().clamp(3, 6))
    }

    pub(crate) fn filter_original(&self, text: &str, is_partial: bool) -> String {
        if !self.config.enabled || !self.config.filter_original || self.patterns.is_empty() {
            return text.to_string();
        }
        self.apply(text, is_partial)
    }

    pub(crate) fn filter_translation(&self, text: &str, is_partial: bool) -> String {
        if !self.config.enabled || !self.config.filter_translation || self.patterns.is_empty() {
            return text.to_string();
        }
        self.apply(text, is_partial)
    }

    fn apply(&self, text: &str, is_partial: bool) -> String {
        if text.is_empty() {
            return String::new();
        }
        let norm = normalize_stream(text);
        if norm.is_empty() {
            return text.to_string();
        }

        let mut output = String::with_capacity(text.len());
        let mut raw_cursor = 0usize;
        let mut idx = 0usize;
        let mut last_match_norm_end = 0usize;

        while idx < norm.len() {
            if norm[idx].ch == '\n' {
                idx += 1;
                continue;
            }
            let mut matched: Option<(&CompiledPattern, usize)> = None;
            for pattern in &self.patterns {
                let len = pattern.chars.len();
                if idx + len > norm.len() {
                    continue;
                }
                if !left_boundary_ok(text, norm[idx].byte_start, pattern.starts_ascii_alnum) {
                    continue;
                }
                let mut same = true;
                for offset in 0..len {
                    if norm[idx + offset].ch != pattern.chars[offset] {
                        same = false;
                        break;
                    }
                }
                if !same {
                    continue;
                }
                let end_byte = norm[idx + len - 1].byte_end;
                if !right_boundary_ok(text, end_byte, pattern.ends_ascii_alnum) {
                    continue;
                }
                matched = Some((pattern, len));
                break;
            }
            if let Some((pattern, len)) = matched {
                let start_byte = norm[idx].byte_start;
                let end_byte = norm[idx + len - 1].byte_end;
                if start_byte > raw_cursor {
                    output.push_str(&text[raw_cursor..start_byte]);
                }
                output.push_str(&self.mask_for(pattern));
                raw_cursor = end_byte;
                idx += len;
                last_match_norm_end = idx;
            } else {
                idx += 1;
            }
        }

        let mut tail_cut_byte = text.len();
        if is_partial && self.config.holdback_enabled && self.max_pattern_len > 1 {
            let search_start =
                last_match_norm_end.max(norm.len().saturating_sub(self.max_pattern_len - 1));
            for k in search_start..norm.len() {
                if norm[k].ch == '\n' {
                    continue;
                }
                let tail_slice = &norm[k..];
                if tail_slice.iter().any(|item| item.ch == '\n') {
                    continue;
                }
                let suf_len = tail_slice.len();
                let is_prefix = self.patterns.iter().any(|pattern| {
                    pattern.chars.len() > suf_len
                        && left_boundary_ok(text, norm[k].byte_start, pattern.starts_ascii_alnum)
                        && tail_slice
                            .iter()
                            .enumerate()
                            .all(|(i, item)| item.ch == pattern.chars[i])
                });
                if is_prefix {
                    tail_cut_byte = norm[k].byte_start;
                    break;
                }
            }
        }

        if tail_cut_byte > raw_cursor {
            let slice = &text[raw_cursor..tail_cut_byte];
            if tail_cut_byte < text.len() {
                output.push_str(slice.trim_end_matches(|c: char| c != '\n' && c.is_whitespace()));
            } else {
                output.push_str(slice);
            }
        }
        output
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn read_file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

enum ReadOutcome {
    Missing,
    Loaded(SubtitleFilterConfig, FileStamp),
    Invalid(String, Option<FileStamp>),
}

fn read_config_from_path(path: &Path) -> ReadOutcome {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ReadOutcome::Missing,
        Err(err) => return ReadOutcome::Invalid(format!("读取文件元数据失败：{err}"), None),
    };
    if !meta.is_file() {
        return ReadOutcome::Invalid("路径不是普通文件".into(), None);
    }
    let stamp = FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    };
    if meta.len() > MAX_FILTER_FILE_BYTES {
        return ReadOutcome::Invalid(
            format!("配置文件体积超出上限（{} bytes）", meta.len()),
            Some(stamp),
        );
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => return ReadOutcome::Invalid(format!("读取配置文件失败：{err}"), Some(stamp)),
    };
    match serde_json::from_str::<SubtitleFilterConfig>(&text) {
        Ok(parsed) => ReadOutcome::Loaded(sanitize_config(parsed), stamp),
        Err(err) => ReadOutcome::Invalid(format!("解析配置 JSON 失败：{err}"), Some(stamp)),
    }
}

struct CachedFilter {
    path: PathBuf,
    stamp: Option<FileStamp>,
    last_stat: Instant,
    compiled: CompiledWordFilter,
}

static FILTER_CACHE: OnceLock<Mutex<Option<CachedFilter>>> = OnceLock::new();

fn cache_slot() -> &'static Mutex<Option<CachedFilter>> {
    FILTER_CACHE.get_or_init(|| Mutex::new(None))
}

fn filter_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(crate::application::data_root::data_root(app)?.join(SUBTITLE_FILTER_FILE))
}

/// 读取当前实时字幕过滤引擎，并在文件 mtime/size 变化时自动热重载（支持外部 `sayit-mcp` 修改实时生效）。
pub(crate) fn current_filter(app: &AppHandle) -> CompiledWordFilter {
    let Ok(path) = filter_path(app) else {
        return CompiledWordFilter::from_config(SubtitleFilterConfig::default());
    };
    current_filter_for_path(&path, false)
}

pub(crate) fn current_filter_for_path(path: &Path, force_stat: bool) -> CompiledWordFilter {
    let mut guard = match cache_slot().lock() {
        Ok(guard) => guard,
        Err(_) => return CompiledWordFilter::from_config(SubtitleFilterConfig::default()),
    };
    let now = Instant::now();
    let prev_valid_same_path = guard
        .as_ref()
        .filter(|entry| entry.path == path)
        .map(|entry| entry.compiled.clone());

    if let Some(entry) = guard.as_mut() {
        if entry.path == path {
            if !force_stat && now.duration_since(entry.last_stat) < STAT_POLL_INTERVAL {
                return entry.compiled.clone();
            }
            entry.last_stat = now;
            let disk_stamp = read_file_stamp(path);
            if disk_stamp == entry.stamp {
                return entry.compiled.clone();
            }
        }
    }

    match read_config_from_path(path) {
        ReadOutcome::Missing => {
            let compiled = CompiledWordFilter::from_config(SubtitleFilterConfig::default());
            *guard = Some(CachedFilter {
                path: path.to_path_buf(),
                stamp: None,
                last_stat: now,
                compiled: compiled.clone(),
            });
            compiled
        }
        ReadOutcome::Loaded(config, stamp) => {
            let compiled = CompiledWordFilter::from_config(config);
            *guard = Some(CachedFilter {
                path: path.to_path_buf(),
                stamp: Some(stamp),
                last_stat: now,
                compiled: compiled.clone(),
            });
            compiled
        }
        ReadOutcome::Invalid(reason, stamp) => {
            eprintln!("[subtitle-filter] 热重载失败（{}）：{reason}", path.display());
            if let Some(prev) = prev_valid_same_path {
                // 文件损坏或短暂不可读时保留上一次有效过滤引擎，避免静默关闭敏感词遮挡。
                if let Some(entry) = guard.as_mut() {
                    entry.last_stat = now;
                    entry.stamp = stamp;
                }
                return prev;
            }
            let compiled = CompiledWordFilter::from_config(SubtitleFilterConfig::default());
            *guard = Some(CachedFilter {
                path: path.to_path_buf(),
                stamp,
                last_stat: now,
                compiled: compiled.clone(),
            });
            compiled
        }
    }
}

pub(crate) fn load_config(app: &AppHandle) -> Result<SubtitleFilterConfig, String> {
    let path = filter_path(app)?;
    Ok(current_filter_for_path(&path, true).config().clone())
}

pub(crate) fn save_config(
    app: &AppHandle,
    config: SubtitleFilterConfig,
) -> Result<SubtitleFilterConfig, String> {
    let path = filter_path(app)?;
    let sanitized = sanitize_config(config);
    write_filter_config_atomically(&path, &sanitized)?;
    let stamp = read_file_stamp(&path);
    let compiled = CompiledWordFilter::from_config(sanitized.clone());
    if let Ok(mut guard) = cache_slot().lock() {
        *guard = Some(CachedFilter {
            path,
            stamp,
            last_stat: Instant::now(),
            compiled,
        });
    }
    Ok(sanitized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(term: &str, aliases: &[&str], replacement: &str) -> SubtitleFilterRule {
        SubtitleFilterRule {
            id: format!("r-{term}"),
            term: term.into(),
            aliases: aliases.iter().map(|s| (*s).into()).collect(),
            replacement: replacement.into(),
            enabled: true,
        }
    }

    fn enabled_filter(rules: Vec<SubtitleFilterRule>) -> CompiledWordFilter {
        CompiledWordFilter::from_config(SubtitleFilterConfig {
            enabled: true,
            filter_original: true,
            filter_translation: true,
            mask_mode: "stars".into(),
            custom_mask: "[已屏蔽]".into(),
            holdback_enabled: true,
            rules,
        })
    }

    #[test]
    fn masks_case_punctuation_fullwidth_and_mixed_cjk_latin_variants() {
        let filter = enabled_filter(vec![
            rule("CCP", &[], ""),
            rule("President Xi", &[], ""),
            rule("天安门 Square", &["天安门广场"], "[敏感词]"),
        ]);

        assert_eq!(
            filter.filter_original("Join C.C.P. server and Ｃ-Ｃ-Ｐ chat", false),
            "Join ***. server and *** chat"
        );
        assert_eq!(
            filter.filter_original("We saw president   xi at 天安门square", false),
            "We saw ****** at [敏感词]"
        );
        assert_eq!(
            filter.filter_translation("不要提天安门广场和关于CCP的事", false),
            "不要提[敏感词]和关于***的事"
        );
    }

    #[test]
    fn ascii_word_boundary_and_clause_punctuation_prevent_false_positives() {
        let filter = enabled_filter(vec![
            rule("CCP", &[], ""),
            rule("ass", &[], ""),
            rule("不安全", &[], ""),
        ]);
        assert_eq!(
            filter.filter_original("classic grass and accp stay intact", false),
            "classic grass and accp stay intact"
        );
        assert_eq!(
            filter.filter_original("关于CCP的讨论", false),
            "关于***的讨论"
        );
        // 逗号与顿号不应跨越分句误杀。
        assert_eq!(
            filter.filter_original("这事不，安全第一；也不、安全第二", false),
            "这事不，安全第一；也不、安全第二"
        );
    }

    #[test]
    fn sanitize_drops_pure_separator_terms_and_deduplicates_normalized_terms() {
        let cfg = sanitize_config(SubtitleFilterConfig {
            enabled: true,
            rules: vec![
                rule("---", &[], ""),
                rule("...", &[], ""),
                rule("CCP", &["C-C-P"], ""),
                rule("c.c.p.", &["中共"], "[屏蔽]"),
            ],
            ..SubtitleFilterConfig::default()
        });
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].term, "CCP");
        assert_eq!(cfg.rules[0].aliases, vec!["中共"]);
        assert_eq!(cfg.rules[0].replacement, "[屏蔽]");
    }

    #[test]
    fn streaming_holdback_prevents_partial_flash_and_flushes_on_mismatch_or_final() {
        let filter = enabled_filter(vec![rule("President Xi", &[], ""), rule("CCP", &[], "")]);

        assert_eq!(
            filter.filter_original("Please ask President", true),
            "Please ask"
        );
        assert_eq!(
            filter.filter_original("Please ask President Xi", true),
            "Please ask ******"
        );
        assert_eq!(
            filter.filter_original("Please ask President Obama", true),
            "Please ask President Obama"
        );
        assert_eq!(
            filter.filter_original("Please ask President", false),
            "Please ask President"
        );
        assert_eq!(filter.filter_original("Server C.C.", true), "Server");
        assert_eq!(filter.filter_original("Server C.C.P.", true), "Server ***.");
    }

    #[test]
    fn respects_independent_original_and_translation_toggles_and_custom_mask() {
        let filter = CompiledWordFilter::from_config(SubtitleFilterConfig {
            enabled: true,
            filter_original: true,
            filter_translation: false,
            mask_mode: "custom".into(),
            custom_mask: "[已隐藏]".into(),
            holdback_enabled: false,
            rules: vec![rule("SecretRoom", &[], "")],
        });
        assert_eq!(
            filter.filter_original("Join SecretRoom now", false),
            "Join [已隐藏] now"
        );
        assert_eq!(
            filter.filter_translation("加入 SecretRoom 吧", false),
            "加入 SecretRoom 吧"
        );
    }

    #[test]
    fn hot_reloads_on_external_update_and_retains_valid_cache_on_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("sayit-word-filter-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SUBTITLE_FILTER_FILE);

        let initial = current_filter_for_path(&path, true);
        assert!(!initial.config().enabled);

        let updated = SubtitleFilterConfig {
            enabled: true,
            rules: vec![rule("AlphaSecret", &["BetaAlias"], "[MASK]")],
            ..SubtitleFilterConfig::default()
        };
        write_filter_config_atomically(&path, &updated).unwrap();

        let reloaded = current_filter_for_path(&path, true);
        assert!(reloaded.config().enabled);
        assert_eq!(reloaded.filter_original("Say BetaAlias", false), "Say [MASK]");

        // 写入损坏 JSON 时保留上一次有效过滤引擎，避免静默停用。
        std::fs::write(&path, "{corrupt json").unwrap();
        let retained = current_filter_for_path(&path, true);
        assert!(retained.config().enabled);
        assert_eq!(retained.filter_original("Say BetaAlias", false), "Say [MASK]");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
