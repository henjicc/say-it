//! 实时字幕过滤热重载缓存与执行入口（复用 `local_rules_engine` 共享引擎）。
//!
//! 唯一持久化文件：`<data_root>/subtitle-filter.json`（主程序与 `sayit-mcp` 共用）。
//! 规则数据与听写「本地规则」完全独立，底层共用同一套 `LocalRule`（查找替换 + 正则表达式 + 黑名单）引擎。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use tauri::AppHandle;

use crate::application::local_rules_engine::{
    apply_local_rules, validate_local_rule, ApplyOptions,
};
pub(crate) use crate::application::local_rules_schema::{
    sanitize_subtitle_filter_config, write_filter_config_atomically, SubtitleFilterConfig,
    MAX_FILTER_FILE_BYTES, SUBTITLE_FILTER_FILE,
};
#[cfg(test)]
pub(crate) use crate::application::local_rules_schema::LocalRule;

const STAT_POLL_INTERVAL: Duration = Duration::from_millis(800);

#[derive(Clone, Debug)]
pub(crate) struct CompiledWordFilter {
    config: SubtitleFilterConfig,
}

impl CompiledWordFilter {
    pub(crate) fn from_config(config: SubtitleFilterConfig) -> Self {
        Self {
            config: sanitize_subtitle_filter_config(config),
        }
    }

    pub(crate) fn config(&self) -> &SubtitleFilterConfig {
        &self.config
    }

    pub(crate) fn filter_original(&self, text: &str, is_partial: bool) -> String {
        if !self.config.enabled || !self.config.filter_original || self.config.rules.is_empty() {
            return text.to_string();
        }
        self.apply(text, is_partial)
    }

    pub(crate) fn filter_translation(&self, text: &str, is_partial: bool) -> String {
        if !self.config.enabled || !self.config.filter_translation || self.config.rules.is_empty() {
            return text.to_string();
        }
        self.apply(text, is_partial)
    }

    fn apply(&self, text: &str, is_partial: bool) -> String {
        let options = ApplyOptions::subtitle_filter(
            &self.config.mask_mode,
            &self.config.custom_mask,
            is_partial,
            self.config.holdback_enabled,
        );
        apply_local_rules(text, &self.config.rules, &options)
            .unwrap_or_else(|_| text.to_string())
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
        Ok(parsed) => ReadOutcome::Loaded(sanitize_subtitle_filter_config(parsed), stamp),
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
    let sanitized = sanitize_subtitle_filter_config(config);
    for rule in sanitized.rules.iter().filter(|r| r.enabled) {
        validate_local_rule(rule)?;
    }
    let path = filter_path(app)?;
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

    fn find_rule(term: &str, aliases: &[&str], replacement: &str) -> LocalRule {
        LocalRule {
            id: format!("r-{term}"),
            enabled: true,
            mode: "find".into(),
            find: term.into(),
            aliases: aliases.iter().map(|s| (*s).into()).collect(),
            flags: "gi".into(),
            replacement: replacement.into(),
            ..LocalRule::default()
        }
    }

    fn regex_rule(name: &str, pattern: &str, flags: &str, replacement: &str) -> LocalRule {
        LocalRule {
            id: format!("re-{name}"),
            enabled: true,
            name: name.into(),
            mode: "regex".into(),
            pattern: pattern.into(),
            flags: flags.into(),
            replacement: replacement.into(),
            ..LocalRule::default()
        }
    }

    fn enabled_filter(rules: Vec<LocalRule>) -> CompiledWordFilter {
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
    fn masks_case_punctuation_fullwidth_mixed_cjk_latin_and_regex_rules() {
        let mut bl_rule = find_rule("Cloud", &[], "[MASK]");
        bl_rule.blacklist = vec!["weather".into()];
        let filter = enabled_filter(vec![
            find_rule("CCP", &[], ""),
            find_rule("President Xi", &[], ""),
            find_rule("天安门 Square", &["天安门广场"], "[敏感词]"),
            bl_rule,
            regex_rule("手机号脱敏", r"1[3-9]\d(\d{4})(\d{4})", "g", "1**$2"),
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
            filter.filter_translation("不要提天安门广场和关于CCP的事，联系13812345678", false),
            "不要提[敏感词]和关于***的事，联系1**5678"
        );
        // 上下文黑名单：含 weather 时跳过 Cloud 规则
        assert_eq!(
            filter.filter_original("Check weather cloud today", false),
            "Check weather cloud today"
        );
        assert_eq!(
            filter.filter_original("Check cloud server today", false),
            "Check [MASK] server today"
        );
    }

    #[test]
    fn ascii_word_boundary_and_clause_punctuation_prevent_false_positives() {
        let filter = enabled_filter(vec![
            find_rule("CCP", &[], ""),
            find_rule("ass", &[], ""),
            find_rule("不安全", &[], ""),
        ]);
        assert_eq!(
            filter.filter_original("classic grass and accp stay intact", false),
            "classic grass and accp stay intact"
        );
        assert_eq!(
            filter.filter_original("关于CCP的讨论", false),
            "关于***的讨论"
        );
        assert_eq!(
            filter.filter_original("这事不，安全第一；也不、安全第二", false),
            "这事不，安全第一；也不、安全第二"
        );
    }

    #[test]
    fn sanitize_drops_pure_separator_terms_and_deduplicates_normalized_terms() {
        let cfg = sanitize_subtitle_filter_config(SubtitleFilterConfig {
            enabled: true,
            rules: vec![
                find_rule("---", &[], ""),
                find_rule("...", &[], ""),
                find_rule("CCP", &["C-C-P"], ""),
                find_rule("c.c.p.", &["中共"], "[屏蔽]"),
                regex_rule("ip", r"\b\d+\.\d+\.\d+\.\d+\b", "g", "[IP]"),
            ],
            ..SubtitleFilterConfig::default()
        });
        assert_eq!(cfg.rules.len(), 2);
        assert_eq!(cfg.rules[0].mode, "find");
        assert_eq!(cfg.rules[0].find, "CCP");
        assert_eq!(cfg.rules[0].aliases, vec!["中共"]);
        assert_eq!(cfg.rules[0].replacement, "[屏蔽]");
        assert_eq!(cfg.rules[1].mode, "regex");
        assert_eq!(cfg.rules[1].pattern, r"\b\d+\.\d+\.\d+\.\d+\b");
    }

    #[test]
    fn streaming_holdback_prevents_partial_flash_and_flushes_on_mismatch_or_final() {
        let filter = enabled_filter(vec![
            find_rule("President Xi", &[], ""),
            find_rule("CCP", &[], ""),
        ]);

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
            rules: vec![find_rule("SecretRoom", &[], "")],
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
        let dir =
            std::env::temp_dir().join(format!("sayit-word-filter-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SUBTITLE_FILTER_FILE);

        let initial = current_filter_for_path(&path, true);
        assert!(!initial.config().enabled);

        let updated = SubtitleFilterConfig {
            enabled: true,
            rules: vec![find_rule("AlphaSecret", &["BetaAlias"], "[MASK]")],
            ..SubtitleFilterConfig::default()
        };
        write_filter_config_atomically(&path, &updated).unwrap();

        let reloaded = current_filter_for_path(&path, true);
        assert!(reloaded.config().enabled);
        assert_eq!(reloaded.filter_original("Say BetaAlias", false), "Say [MASK]");

        std::fs::write(&path, "{corrupt json").unwrap();
        let retained = current_filter_for_path(&path, true);
        assert!(retained.config().enabled);
        assert_eq!(retained.filter_original("Say BetaAlias", false), "Say [MASK]");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
